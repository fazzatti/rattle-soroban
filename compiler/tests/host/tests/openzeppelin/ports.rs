//! Compare independent implementations, with no client in the call path.
//! Both hosts use the same inputs, deterministic IDs and authorization seeds.
use super::super::support::*;
use super::reference;
use soroban_sdk::{
    testutils::Address as _,
    vec,
    xdr::{ContractExecutable, Hash, LedgerEntryData, LedgerKey, ScAddress, ScSpecEntry, ScVal},
    Address, ConstructorArgs, Env, Error, IntoVal, String as Text, Symbol, TryFromVal, Val, Vec,
};
use std::collections::BTreeSet;

mod asset;
mod collection;
#[path = "../support/creation.rs"]
mod creation;
mod history;
mod vault;

use history::History;

fn bytes(name: &str) -> [std::vec::Vec<u8>; 2] {
    match name {
        "vault" => [reference("fungible_vault_example"), VAULT.to_vec()],
        "collectible" => [reference("nft_enumerable_example"), COLLECTIBLE.to_vec()],
        "rwa" => [reference("rwa_token_example"), RWA.to_vec()],
        _ => panic!("unknown OpenZeppelin fixture {name}"),
    }
}

fn setup() -> Env {
    let e = environment();
    e.mock_all_auths();
    e
}

// Object handles belong to one environment. Cross the boundary using the
// same XDR values a transaction would deliver, including constructor args.
fn copy_args(src: &Env, dst: &Env, args: &Vec<Val>) -> Vec<Val> {
    let mut copy = Vec::new(dst);
    for arg in args.iter() {
        let value = ScVal::try_from_val(src, &arg).unwrap();
        copy.push_back(Val::try_from_val(dst, &value).unwrap());
    }
    copy
}

fn other_address(e: &Env, a: &Address) -> Address {
    Address::try_from_val(e, &ScAddress::from(a)).unwrap()
}

// The compliance contract is independent on each side as well. Compare
// every policy key, value and TTL, allowing just its two known code hashes.
static RUST_POLICY: std::sync::LazyLock<std::vec::Vec<u8>> = std::sync::LazyLock::new(|| {
    let path = std::env::var_os("RATTLE_RUST_POLICY")
        .expect("build the Rust policy with make test-openzeppelin");
    let bytes = std::fs::read(path).unwrap();
    assert_ne!(bytes.as_slice(), POLICY.as_slice());
    bytes
});

#[test]
fn the_host_executes_the_verified_cli_outputs_byte_for_byte() {
    let dir = super::directory("RATTLE_VERIFIED_PORTS");
    for (name, guest) in [
        ("rwa", &RWA),
        ("policy", &POLICY),
        ("vault", &VAULT),
        ("collectible", &COLLECTIBLE),
    ] {
        let verified = std::fs::read(dir.join(format!("{name}.wasm"))).unwrap();
        assert!(
            verified == guest.as_slice(),
            "CLI and host bytes differ for {name}"
        );
    }
}

fn digest(e: &Env, wasm: &[u8]) -> Hash {
    Hash(
        e.crypto()
            .sha256(&soroban_sdk::Bytes::from_slice(e, wasm))
            .to_array(),
    )
}

fn normalize(
    state: &mut soroban_sdk::testutils::Snapshot,
    policy: Option<&Hash>,
    skip: Option<&ScAddress>,
) {
    state.ledger.ledger_entries.retain(|(key, _)| match &**key {
        LedgerKey::ContractCode(_) => false,
        LedgerKey::ContractData(k) => Some(&k.contract) != skip,
        _ => true,
    });
    if let Some(expected) = policy {
        let mut matches = 0;
        for (_, (entry, _)) in &mut state.ledger.ledger_entries {
            if let LedgerEntryData::ContractData(data) = &mut entry.data {
                if data.key == ScVal::LedgerKeyContractInstance {
                    if let ScVal::ContractInstance(contract) = &mut data.val {
                        if contract.executable == ContractExecutable::Wasm(expected.clone()) {
                            contract.executable = ContractExecutable::default();
                            matches += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(matches, 1, "the expected compliance module must be live");
    }
    state.ledger.ledger_entries.sort_by(|a, b| a.0.cmp(&b.0));
}

struct Pair<'a> {
    policies: [Option<Hash>; 2],
    e: &'a Env,
    other: Env,
    name: &'static str,
    native: Address,
    target: Address,
    missing: BTreeSet<String>,
}

impl<'a> Pair<'a> {
    fn new(
        e: &'a Env,
        other: Env,
        name: &'static str,
        guest: &[u8],
        init: impl ConstructorArgs,
        count: usize,
    ) -> Self {
        let policies = if name == "rwa_token_example" {
            [Some(digest(e, &POLICY)), Some(digest(&other, &RUST_POLICY))]
        } else {
            [None, None]
        };
        let mut a = e.to_snapshot();
        let mut b = other.to_snapshot();
        normalize(&mut a, policies[0].as_ref(), None);
        normalize(&mut b, policies[1].as_ref(), None);
        assert_eq!(a.ledger, b.ledger, "initial state");
        let original = reference(name);
        assert_ne!(guest, original, "{name} requires two independent binaries");
        let args = init.into_val(e);
        let native = e.register(guest, args.clone());
        let target = other.register(original.as_slice(), copy_args(e, &other, &args));
        assert_eq!(ScAddress::from(&native), ScAddress::from(&target));
        let mut a = e.to_snapshot();
        let mut b = other.to_snapshot();
        assert_eq!(a.events, b.events, "{name} constructor events");
        // The host embeds the uploaded Wasm hash in the create authorization.
        // Check each against the actual guest before comparing the entire tree.
        use soroban_sdk::xdr::SorobanAuthorizedFunction;
        for (env, auth, wasm) in [
            (e, &mut a.auth, guest),
            (&other, &mut b.auth, original.as_slice()),
        ] {
            let creation = &mut auth.0.last_mut().unwrap()[0].1.function;
            let SorobanAuthorizedFunction::CreateContractV2HostFn(args) = creation else {
                panic!("expected a create authorization for {name}");
            };
            assert_eq!(args.executable, ContractExecutable::Wasm(digest(env, wasm)));
            args.executable = ContractExecutable::Wasm(Hash([0; 32]));
        }
        assert_eq!(
            a.auth.0.last(),
            b.auth.0.last(),
            "{name} constructor authorization"
        );
        let missing = soroban_spec::read::from_wasm(&original)
            .unwrap()
            .into_iter()
            .filter_map(|entry| match entry {
                ScSpecEntry::FunctionV0(f) => Some(f.name.0.to_utf8_string().unwrap()),
                _ => None,
            })
            .filter(|n| !n.starts_with("__"))
            .collect::<BTreeSet<_>>();
        assert_eq!(missing.len(), count);
        Self {
            e,
            name,
            native,
            other,
            target,
            missing,
            policies,
        }
    }

    #[track_caller]
    fn expect(
        &mut self,
        name: &str,
        args: impl IntoVal<Env, Vec<Val>>,
        expected: impl IntoVal<Env, Val>,
    ) {
        let expect = ScVal::try_from_val(self.e, &expected.into_val(self.e)).unwrap();
        assert_eq!(self.compare(name, args), Ok(expect), "{}.{name}", self.name);
        self.missing.remove(name);
    }

    #[track_caller]
    fn fails(&self, name: &str, args: impl IntoVal<Env, Vec<Val>>, code: u32) {
        assert_eq!(
            self.compare(name, args),
            Err(Error::from_contract_error(code)),
            "{}.{name}",
            self.name
        );
    }

    #[track_caller]
    fn compare(&self, name: &str, args: impl IntoVal<Env, Vec<Val>>) -> Result<ScVal, Error> {
        let live_state = |e: &Env| {
            use soroban_sdk::xdr::ContractDataDurability;
            let mut snapshot = e.to_ledger_snapshot();
            let now = snapshot.sequence_number;
            // SDK tests advance the clock without a ledger close. A read
            // evicts expired temporary keys even if the call rolls back.
            snapshot.ledger_entries.retain(|(k, (_, until))| {
                !matches!(&**k, LedgerKey::ContractData(d) if
                    d.durability == ContractDataDurability::Temporary
                    && until.is_some_and(|last| last < now))
            });
            snapshot
        };
        let invoke = |e: &Env, target: &Address, args: Vec<Val>| {
            let before = live_state(e);
            match e.try_invoke_contract::<Val, Error>(target, &Symbol::new(e, name), args) {
                Ok(value) => Ok(ScVal::try_from_val(e, &value.unwrap()).unwrap()),
                Err(error) => {
                    assert_eq!(
                        before,
                        live_state(e),
                        "{}.{name} did not roll back",
                        self.name
                    );
                    Err(error.unwrap())
                }
            }
        };
        let input = args.into_val(self.e);
        let right_args = copy_args(self.e, &self.other, &input);
        let left = invoke(self.e, &self.native, input);
        let right = invoke(&self.other, &self.target, right_args);
        assert_eq!(left, right, "{}.{name} return or error", self.name);
        let mut a = self.e.to_snapshot();
        let mut b = self.other.to_snapshot();
        assert_eq!(a.events, b.events, "{}.{name} events", self.name);
        assert_eq!(
            a.auth.0.last(),
            b.auth.0.last(),
            "{}.{name} authorization",
            self.name
        );
        // Application keys are intentionally upgrade-compatible with our
        // existing deployments. Check them through the common public API.
        // Every other contract, including the underlying asset and policy,
        // must end with identical ledger entries and lifetimes.
        let own = ScAddress::from(&self.native);
        normalize(&mut a, self.policies[0].as_ref(), Some(&own));
        normalize(&mut b, self.policies[1].as_ref(), Some(&own));
        assert_eq!(a.ledger, b.ledger, "{}.{name} external state", self.name);

        left
    }

    // Upgrades retain the existing storage enum. Compare each corresponding
    // record by its physical lifetime, even when the two key names differ.
    #[track_caller]
    fn check_ttl(&self, local: &str, original: &str, arg: impl IntoVal<Env, Val>, expected: u32) {
        use soroban_sdk::testutils::storage::Persistent;
        let arg = arg.into_val(self.e);
        let left: Vec<Val> = vec![self.e, Symbol::new(self.e, local).into_val(self.e), arg];
        let right = copy_args(
            self.e,
            &self.other,
            &vec![self.e, Symbol::new(self.e, original).into_val(self.e), arg],
        );
        let read = |e: &Env, address: &Address, key: &Vec<Val>| {
            e.as_contract(address, || {
                let persistent = e.storage().persistent();
                assert!(persistent.has(key), "Missing persistent key {key:?}");
                persistent.get_ttl(key)
            })
        };
        let reference = read(&self.other, &self.target, &right);
        assert_eq!(
            reference, expected,
            "{}.{original} reference lifetime",
            self.name
        );
        assert_eq!(
            read(self.e, &self.native, &left),
            reference,
            "{}.{local} lifetime",
            self.name
        );
    }

    // A matching error is insufficient if both guests failed before auth.
    #[track_caller]
    fn unsigned(&self, name: &str, args: impl IntoVal<Env, Vec<Val>>) {
        use soroban_sdk::{
            testutils::EnvTestConfig,
            xdr::{ScErrorCode, ScErrorType},
        };
        let copy = |e: &Env| {
            let mut test = Env::from_snapshot(e.to_snapshot());
            test.set_config(EnvTestConfig {
                capture_snapshot_at_drop: false,
            });
            test.mock_all_auths();
            test
        };
        let args = args.into_val(self.e);
        let e = copy(self.e);
        let other = copy(&self.other);
        let authorized = Pair {
            policies: self.policies.clone(),
            e: &e,
            name: self.name,
            native: other_address(&e, &self.native),
            target: other_address(&other, &self.target),
            other,
            missing: BTreeSet::new(),
        };
        authorized
            .compare(name, copy_args(self.e, &e, &args))
            .unwrap();
        assert!(!e.auths().is_empty(), "{name} never requested a signature");
        self.e.set_auths(&[]);
        self.other.set_auths(&[]);
        // The outer invocation reports an unhandled guest failure. The
        // successful control above differs only in authorization mode.
        assert_eq!(
            self.compare(name, args),
            Err(Error::from_type_and_code(
                ScErrorType::Context,
                ScErrorCode::InvalidAction
            )),
            "{name}"
        );
    }

    fn finish(self) {
        assert!(
            self.missing.is_empty(),
            "missing calls to {}: {:?}",
            self.name,
            self.missing
        );
    }
}

#[test]
fn both_vaults_settle_every_share_and_match_all_twenty_five_methods() {
    fn ledger(e: &Env) -> [Address; 3] {
        let alice = Address::generate(e);
        let bob = Address::generate(e);
        let underlying = asset(e, &alice);
        [alice, bob, underlying]
    }
    let e = setup();
    let other = setup();
    let [alice, bob, underlying] = ledger(&e);
    assert_eq!(
        ledger(&other),
        [alice.clone(), bob.clone(), underlying.clone()]
    );
    let label = Text::from_str(&e, "Testnet Vault Share");
    let ticker = Text::from_str(&e, "TVS");
    let name = "fungible_vault_example";
    let mut v = Pair::new(
        &e,
        other,
        name,
        VAULT.as_slice(),
        (&label, &ticker, &underlying, 0u32),
        25,
    );
    v.expect("name", (), label);
    v.expect("symbol", (), ticker);
    v.expect("decimals", (), 7u32);
    v.expect("query_asset", (), &underlying);
    v.expect("max_deposit", (&alice,), i128::MAX - 1);
    v.expect("max_mint", (&alice,), i128::MAX - 1);
    v.expect("preview_deposit", (80i128,), 80i128);
    v.expect("convert_to_shares", (80i128,), 80i128);
    v.expect("deposit", (80i128, &alice, &alice, &alice), 80i128);
    v.expect("preview_mint", (20i128,), 20i128);
    v.expect("mint", (20i128, &alice, &alice, &alice), 20i128);
    v.expect("transfer", (&alice, &bob, 15i128), ());
    v.expect("approve", (&alice, &bob, 18i128, 110u32), ());
    v.expect("transfer_from", (&bob, &alice, &bob, 10i128), ());
    v.expect("allowance", (&alice, &bob), 8i128);
    v.expect("balance", (&bob,), 25i128);
    v.expect("max_redeem", (&bob,), 25i128);
    v.expect("preview_redeem", (25i128,), 25i128);
    v.expect("convert_to_assets", (25i128,), 25i128);
    v.expect("redeem", (25i128, &bob, &bob, &bob), 25i128);
    v.expect("max_withdraw", (&alice,), 75i128);
    v.expect("preview_withdraw", (75i128,), 75i128);
    v.expect("withdraw", (75i128, &alice, &alice, &alice), 75i128);
    v.expect("total_assets", (), 0i128);
    v.expect("total_supply", (), 0i128);
    let shares = soroban_sdk::token::TokenClient::new(&e, &underlying);
    let original =
        soroban_sdk::token::TokenClient::new(&v.other, &other_address(&v.other, &underlying));
    assert_eq!(shares.balance(&bob), 25);
    assert_eq!(original.balance(&other_address(&v.other, &bob)), 25);
    assert_eq!(shares.balance(&alice), 99_975);
    assert_eq!(original.balance(&other_address(&v.other, &alice)), 99_975);
    v.finish();
}

#[test]
fn both_collections_agree_on_all_seventeen_enumerable_nft_methods() {
    let e = setup();
    let other = setup();
    let parties: [Address; 4] = std::array::from_fn(|_| Address::generate(&e));
    assert_eq!(parties, std::array::from_fn(|_| Address::generate(&other)));
    let [owner, seller, buyer, broker] = parties;
    let uri = Text::from_str(&e, "ipfs://gallery/");
    let label = Text::from_str(&e, "Gallery");
    let ticker = Text::from_str(&e, "ART");
    let name = "nft_enumerable_example";
    let mut n = Pair::new(
        &e,
        other,
        name,
        COLLECTIBLE.as_slice(),
        (&uri, &label, &ticker, &owner),
        17,
    );
    n.expect("name", (), label);
    n.expect("symbol", (), ticker);
    n.expect("mint", (&seller,), 0u32);
    n.expect("mint", (&seller,), 1u32);
    n.expect("mint", (&seller,), 2u32);
    n.expect("token_uri", (0u32,), Text::from_str(&e, "ipfs://gallery/0"));
    n.expect("approve", (&seller, &broker, 0u32, 110u32), ());
    n.expect("get_approved", (0u32,), Some(broker.clone()));
    n.expect("transfer_from", (&broker, &seller, &buyer, 0u32), ());
    n.expect("owner_of", (0u32,), &buyer);
    n.expect("transfer", (&seller, &buyer, 2u32), ());
    n.expect("approve_for_all", (&seller, &broker, 110u32), ());
    n.expect("is_approved_for_all", (&seller, &broker), true);
    n.expect("burn_from", (&broker, &seller, 1u32), ());
    n.expect("burn", (&buyer, 0u32), ());
    n.expect("total_supply", (), 1u32);
    n.expect("balance", (&buyer,), 1u32);
    n.expect("get_token_id", (0u32,), 2u32);
    n.expect("get_owner_token_id", (&buyer, 0u32), 2u32);
    n.finish();
}

#[test]
fn regulated_assets_match_issuance_allowances_locks_and_recovery_across_the_full_interface() {
    use super::super::rwa::PolicyClient;
    let e = setup();
    let other = setup();
    let parties: [Address; 5] = std::array::from_fn(|_| Address::generate(&e));
    let remote = std::array::from_fn(|_| Address::generate(&other));
    assert_eq!(parties, remote);
    let [admin, manager, alice, bob, replacement] = parties;
    let [remote_admin, remote_manager, remote_alice, remote_bob, remote_replacement] = remote;
    let native_policy = policy(&e, &admin, &manager);
    let upstream_policy = other.register(RUST_POLICY.as_slice(), (&remote_admin, &remote_manager));

    let label = Text::from_str(&e, "Testnet Participation Unit");
    let ticker = Text::from_str(&e, "TPU");
    let name = "rwa_token_example";
    let mut t = Pair::new(
        &e,
        other,
        name,
        RWA.as_slice(),
        (
            &label,
            &ticker,
            &admin,
            &manager,
            &native_policy,
            &native_policy,
        ),
        47,
    );
    let ours = PolicyClient::new(&e, &native_policy);
    let theirs = PolicyClient::new(&t.other, &upstream_policy);
    ours.bind_token(&t.native, &admin);
    theirs.bind_token(&t.target, &remote_admin);
    t.expect("name", (), label);
    t.expect("symbol", (), ticker);
    t.expect("decimals", (), 7u32);
    t.expect("get_admin", (), Some(admin.clone()));

    // The upstream constructor intentionally leaves these getters unset.
    t.fails("onchain_id", (), 308);
    t.fails("version", (), 309);
    assert!(t.missing.remove("onchain_id"));
    assert!(t.missing.remove("version"));
    t.expect("set_compliance", (&native_policy, &manager), ());
    t.expect("set_identity_verifier", (&native_policy, &manager), ());

    t.expect("compliance", (), &native_policy);
    t.expect("identity_verifier", (), &native_policy);
    ours.set_eligibility(&alice, &1, &2_000);
    theirs.set_eligibility(&remote_alice, &1, &2_000);
    ours.set_eligibility(&bob, &1, &2_000);
    theirs.set_eligibility(&remote_bob, &1, &2_000);
    ours.set_eligibility(&manager, &1, &2_000);
    theirs.set_eligibility(&remote_manager, &1, &2_000);
    ours.set_eligibility(&replacement, &1, &2_000);
    theirs.set_eligibility(&remote_replacement, &1, &2_000);

    let role = Symbol::new(&e, "reviewer");
    let lead = Symbol::new(&e, "manager");
    t.expect("set_role_admin", (&role, &lead), ());
    t.expect("get_role_admin", (&role,), Some(lead.clone()));
    t.expect("grant_role", (&alice, &role, &manager), ());
    t.expect("has_role", (&alice, &role), Some(0u32));
    t.expect("get_role_member", (&role, 0u32), &alice);
    t.expect("get_role_member_count", (&role,), 1u32);
    t.expect("revoke_role", (&alice, &role, &manager), ());
    t.expect("get_existing_roles", (), vec![&e, lead.clone()]);

    let holders = vec![&e, alice.clone(), bob.clone()];
    t.expect("mint", (&alice, 1_000i128, &manager), ());
    t.expect(
        "batch_mint",
        (&holders, vec![&e, 100i128, 200], &manager),
        (),
    );
    t.expect("burn", (&alice, 50i128, &manager), ());
    t.expect("batch_burn", (&holders, vec![&e, 20i128, 40], &manager), ());
    t.expect("transfer", (&alice, &bob, 100i128), ());
    t.expect(
        "batch_transfer",
        (&alice, vec![&e, bob.clone()], vec![&e, 50i128]),
        (),
    );
    t.expect("forced_transfer", (&bob, &alice, 30i128, &manager), ());
    t.expect("approve", (&alice, &manager, 25i128, 120u32), ());
    t.expect("transfer_from", (&manager, &alice, &bob, 20i128), ());
    t.expect("allowance", (&alice, &manager), 5i128);
    t.expect(
        "batch_forced_transfer",
        (
            vec![&e, bob.clone()],
            vec![&e, alice.clone()],
            vec![&e, 10i128],
            &manager,
        ),
        (),
    );
    t.expect("total_supply", (), 1_190i128);
    t.expect("balance", (&alice,), 900i128);
    t.expect("balance", (&bob,), 290i128);
    t.expect("freeze_partial_tokens", (&alice, 100i128, &manager), ());
    t.expect("unfreeze_partial_tokens", (&alice, 70i128, &manager), ());
    t.expect(
        "batch_freeze_partial_tokens",
        (&holders, vec![&e, 10i128, 20], &manager),
        (),
    );
    t.expect(
        "batch_unfreeze_partial_tokens",
        (&holders, vec![&e, 5i128, 10], &manager),
        (),
    );
    t.expect("get_frozen_tokens", (&alice,), 35i128);
    t.expect("pause", (&admin,), ());
    t.expect("paused", (), true);
    t.expect("unpause", (&admin,), ());
    t.expect(
        "batch_set_address_frozen",
        (&holders, vec![&e, true, true], &manager),
        (),
    );
    t.expect("set_address_frozen", (&bob, false, &manager), ());
    t.expect("is_frozen", (&alice,), true);
    ours.approve_recovery(&alice, &replacement, &1_500);
    theirs.approve_recovery(&remote_alice, &remote_replacement, &1_500);
    t.expect("recover_balance", (&alice, &replacement, &manager), true);
    t.expect("is_frozen", (&replacement,), true);
    t.expect("balance", (&replacement,), 900i128);
    t.expect("get_frozen_tokens", (&replacement,), 35i128);
    assert_eq!(ours.recovery_target(&alice), None);
    assert_eq!(theirs.recovery_target(&remote_alice), None);
    t.expect("transfer_admin_role", (&bob, 110u32), ());
    t.expect("accept_admin_transfer", (), ());
    t.expect("get_admin", (), Some(bob.clone()));
    t.expect("renounce_role", (&lead, &manager), ());
    t.expect("renounce_admin", (), ());
    t.expect("get_admin", (), None::<Address>);
    t.finish();
}
