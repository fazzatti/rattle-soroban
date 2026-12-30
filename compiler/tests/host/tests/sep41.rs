//! Run both deployed Wasms against fresh, deterministic SDK hosts. No network,
//! compiler, transaction simulator or native implementation participates.
use soroban_sdk::{
    contracttype,
    testutils::{
        storage::{Persistent, Temporary},
        Address as _, AuthorizedFunction, EnvTestConfig, Events as _, Ledger, MuxedAddress as _,
        Snapshot,
    },
    xdr::{
        ContractEventBody, ContractExecutable, Hash, LedgerEntryData, LedgerKey, ScAddress,
        ScErrorCode, ScErrorType, ScVal, SorobanAuthorizedFunction,
    },
    Address, Bytes, Env, Error, IntoVal, Map, MuxedAddress, String, Symbol, TryFromVal, Val, Vec,
};
use std::path::PathBuf;

#[path = "sep41/metadata.rs"]
mod metadata;
#[path = "sep41/wide.rs"]
mod wide;

const ISSUE: i128 = 1_000_000_000_000;

// Independent wire expectations. The record names do not appear in the maps.
#[contracttype]
struct Parties {
    owner: Address,
    spender: Address,
}

#[contracttype]
#[derive(Debug, Eq, PartialEq)]
struct Grant {
    amount: i128,
    live_until_ledger: u32,
}

#[contracttype]
struct Units {
    amount: i128,
}

#[contracttype]
struct Routed {
    amount: i128,
    to_muxed_id: Option<u64>,
}

struct Host {
    env: Env,
    id: Address,
    owner: Address,
    spender: Address,
    code: Hash,
}

impl Host {
    fn grant_key(&self) -> (Symbol, Parties) {
        (
            Symbol::new(&self.env, "Allowance"),
            Parties {
                owner: self.owner.clone(),
                spender: self.spender.clone(),
            },
        )
    }

    fn deploy(wasm: &[u8], ledger: u32) -> Self {
        let env = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        env.ledger().set_sequence_number(ledger);
        env.ledger().set_max_entry_ttl(1_000_000);
        env.ledger().set_min_persistent_entry_ttl(20_000);
        env.ledger().set_min_temp_entry_ttl(5);
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let spender = Address::generate(&env);
        let code = Hash(
            env.crypto()
                .sha256(&Bytes::from_slice(&env, wasm))
                .to_array(),
        );
        let id = env.register(wasm, (&owner,));
        Self {
            env,
            id,
            owner,
            spender,
            code,
        }
    }

    // Only the program bytes and their hash differ. Check the actual hash at
    // both references before substituting it, and retain the code lifetime.
    fn snapshot(&self, constructor: bool) -> (Snapshot, u32) {
        let mut s = self.env.to_snapshot();
        let mut code_until = None;
        s.ledger.ledger_entries.retain(|(k, (_, until))| {
            if let LedgerKey::ContractCode(key) = &**k {
                assert_eq!(key.hash, self.code);
                assert!(code_until.replace(until.unwrap()).is_none());
                return false;
            }
            true
        });
        let executable = ContractExecutable::Wasm(self.code.clone());
        let mut instances = 0;
        for (_, (entry, _)) in &mut s.ledger.ledger_entries {
            if let LedgerEntryData::ContractData(data) = &mut entry.data {
                if let ScVal::ContractInstance(instance) = &mut data.val {
                    assert_eq!(data.contract, ScAddress::from(&self.id));
                    assert_eq!(instance.executable, executable);
                    instance.executable = ContractExecutable::Wasm(Hash([0; 32]));
                    instances += 1;
                }
            }
        }
        assert_eq!(instances, 1);
        s.ledger.ledger_entries.sort_by(|a, b| a.0.cmp(&b.0));
        if constructor {
            let auth = s.auth.0.last_mut().unwrap();
            assert_eq!(auth.len(), 1);
            let SorobanAuthorizedFunction::CreateContractV2HostFn(create) = &mut auth[0].1.function
            else {
                panic!("expected create-contract authorization");
            };
            assert_eq!(create.executable, executable);
            create.executable = ContractExecutable::Wasm(Hash([0; 32]));
            assert!(auth[0].1.sub_invocations.is_empty());
        }
        (s, code_until.unwrap())
    }

    fn invoke(&self, name: &str, args: Vec<Val>) -> Result<ScVal, Error> {
        let e = &self.env;
        let before = e.to_ledger_snapshot();
        match e.try_invoke_contract::<Val, Error>(&self.id, &Symbol::new(e, name), args) {
            Ok(v) => Ok(ScVal::try_from_val(e, &v.unwrap()).unwrap()),
            Err(error) => {
                assert_eq!(
                    before,
                    e.to_ledger_snapshot(),
                    "{name} rollback including TTL"
                );
                assert!(
                    e.events().all().events().is_empty(),
                    "{name} committed an event"
                );
                Err(error.unwrap())
            }
        }
    }
}

struct Pair {
    cpu: Host,
    memory: Host,
}

impl Pair {
    fn new(cpu: &[u8], memory: &[u8]) -> Self {
        Self::at(cpu, memory, 100)
    }

    fn at(cpu: &[u8], memory: &[u8], ledger: u32) -> Self {
        let p = Self {
            cpu: Host::deploy(cpu, ledger),
            memory: Host::deploy(memory, ledger),
        };
        assert_ne!(p.cpu.code, p.memory.code);
        assert_eq!(ScAddress::from(&p.cpu.id), ScAddress::from(&p.memory.id));
        p.compare("__constructor");
        p.event("mint", &[&p.cpu.owner], Units { amount: ISSUE });
        p
    }

    #[track_caller]
    fn compare(&self, name: &str) {
        let (a, a_ttl) = self.cpu.snapshot(name == "__constructor");
        let (b, b_ttl) = self.memory.snapshot(name == "__constructor");
        assert_eq!(a_ttl, b_ttl, "{name} code lifetime");
        assert_eq!(a.ledger, b.ledger, "{name} ledger values and lifetimes");
        assert_eq!(
            a.auth.0.last(),
            b.auth.0.last(),
            "{name} authorization tree"
        );
        assert_eq!(a.events, b.events, "{name} event XDR");
    }

    fn advance(&self, ledger: u32) {
        for host in [&self.cpu, &self.memory] {
            host.env.ledger().set_sequence_number(ledger);
        }
    }

    // Never copy host-local object handles into the peer environment.
    #[track_caller]
    fn call(&self, name: &str, args: impl IntoVal<Env, Vec<Val>>) -> Result<ScVal, Error> {
        let e = &self.cpu.env;
        let other = &self.memory.env;
        let args = args.into_val(e);
        let mut copy = Vec::new(other);
        for v in args.iter() {
            let wire = ScVal::try_from_val(e, &v).unwrap();
            copy.push_back(Val::try_from_val(other, &wire).unwrap());
        }
        let result = self.cpu.invoke(name, args.clone());
        assert_eq!(result, self.memory.invoke(name, copy), "{name} result");
        self.compare(name);
        if result.is_ok() {
            let auth = e.auths();
            if matches!(
                name,
                "approve" | "transfer" | "transfer_from" | "burn" | "burn_from"
            ) {
                // In SEP-41 the first argument is always the principal. In
                // particular, delegated operations authorize only the spender.
                assert_eq!(auth.len(), 1, "{name}");
                assert_eq!(
                    auth[0].0,
                    Address::try_from_val(e, &args.get(0).unwrap()).unwrap()
                );
                assert_eq!(
                    auth[0].1.function,
                    AuthorizedFunction::Contract((self.cpu.id.clone(), Symbol::new(e, name), args))
                );
                assert!(auth[0].1.sub_invocations.is_empty());
                assert_eq!(e.events().all().events().len(), 1, "{name}");
            } else {
                assert!(auth.is_empty(), "{name}");
                assert!(e.events().all().events().is_empty(), "{name}");
            }
        }
        result
    }

    #[track_caller]
    fn expect(&self, name: &str, args: impl IntoVal<Env, Vec<Val>>, value: impl IntoVal<Env, Val>) {
        let e = &self.cpu.env;
        let expected = ScVal::try_from_val(e, &value.into_val(e)).unwrap();
        assert_eq!(self.call(name, args), Ok(expected), "{name}");
    }

    #[track_caller]
    fn reject(&self, name: &str, args: impl IntoVal<Env, Vec<Val>>, code: u32) {
        assert_eq!(
            self.call(name, args),
            Err(Error::from_contract_error(code)),
            "{name}"
        );
    }

    #[track_caller]
    fn event(&self, topic: &str, parties: &[&Address], data: impl IntoVal<Env, Val>) {
        let e = &self.cpu.env;
        let events = e.events().all().filter_by_contract(&self.cpu.id);
        assert_eq!(events.events().len(), 1, "{topic}");
        let ContractEventBody::V0(body) = &events.events()[0].body;
        assert_eq!(body.topics.len(), parties.len() + 1);
        assert_eq!(body.topics[0], ScVal::Symbol(topic.try_into().unwrap()));
        for (i, party) in parties.iter().enumerate() {
            assert_eq!(body.topics[i + 1], ScVal::Address(ScAddress::from(*party)));
        }
        assert_eq!(
            body.data,
            ScVal::try_from_val(e, &data.into_val(e)).unwrap()
        );
    }

    fn balance_ttl(&self, ttl: u32) {
        for host in [&self.cpu, &self.memory] {
            let e = &host.env;
            let key = (Symbol::new(e, "Balance"), &host.owner);
            e.as_contract(&host.id, || {
                assert_eq!(e.storage().persistent().get_ttl(&key), ttl)
            });
        }
    }

    fn grant(&self, expected: Option<(i128, u32, u32)>) {
        for host in [&self.cpu, &self.memory] {
            let e = &host.env;
            let key = host.grant_key();
            e.as_contract(&host.id, || {
                let storage = e.storage().temporary();
                if let Some((amount, live_until_ledger, ttl)) = expected {
                    assert_eq!(
                        storage.get::<_, Grant>(&key),
                        Some(Grant {
                            amount,
                            live_until_ledger
                        })
                    );
                    assert_eq!(storage.get_ttl(&key), ttl);
                } else {
                    assert!(!storage.has(&key));
                }
            });
        }
    }

    // Supply a prior ledger entry, even one that approve cannot produce.
    // Copy the wire value across environments, never an object handle.
    fn seed_grant(&self, raw: Val) {
        let wire = ScVal::try_from_val(&self.cpu.env, &raw).unwrap();
        for host in [&self.cpu, &self.memory] {
            let e = &host.env;
            let value = Val::try_from_val(e, &wire).unwrap();
            e.as_contract(&host.id, || {
                e.storage().temporary().set(&host.grant_key(), &value);
            });
        }
    }

    fn raw_grant(&self, expected: impl IntoVal<Env, Val>) {
        let e = &self.cpu.env;
        let wire = ScVal::try_from_val(e, &expected.into_val(e)).unwrap();
        for host in [&self.cpu, &self.memory] {
            let e = &host.env;
            e.as_contract(&host.id, || {
                let value = e
                    .storage()
                    .temporary()
                    .get::<_, Val>(&host.grant_key())
                    .unwrap();
                assert_eq!(ScVal::try_from_val(e, &value).unwrap(), wire);
            });
        }
    }
}

fn direct(p: Pair) {
    let e = &p.cpu.env;
    let owner = &p.cpu.owner;
    let dest = Address::from_str(
        e,
        "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
    );
    p.expect("name", (), String::from_str(e, "SEP-41 Test Units"));
    p.expect("symbol", (), String::from_str(e, "TST41"));
    p.expect("decimals", (), 7u32);
    p.balance_ttl(19_999);
    p.expect("balance", (owner,), ISSUE);
    p.balance_ttl(518_400);
    p.advance(17_379);
    p.expect("balance", (owner,), ISSUE);
    p.balance_ttl(501_121);
    p.advance(17_380);
    p.expect("balance", (owner,), ISSUE);
    p.balance_ttl(518_400);
    p.expect("balance", (&dest,), 0i128);
    p.expect("transfer", (owner, owner, ISSUE), ());
    p.event("transfer", &[owner, owner], ISSUE);
    p.expect("balance", (owner,), ISSUE);
    p.expect("transfer", (owner, &dest, 10i128), ());
    p.event("transfer", &[owner, &dest], 10i128);
    for id in [0, 17, u64::MAX] {
        p.expect("transfer", (owner, MuxedAddress::new(&dest, id), 2i128), ());
        p.event(
            "transfer",
            &[owner, &dest],
            Routed {
                amount: 2,
                to_muxed_id: Some(id),
            },
        );
    }
    p.expect("balance", (&dest,), 16i128);
    p.expect("burn", (owner, 3i128), ());
    p.event("burn", &[owner], Units { amount: 3 });
    p.expect("balance", (owner,), ISSUE - 19);
}

// Build the named self_transfer case from the constructor using public
// methods only. The SMT witness itself promises no deployment history.
fn delegated_boundary(p: Pair) {
    let owner = &p.cpu.owner;
    let op = &p.cpu.spender;
    p.expect("burn", (owner, ISSUE - 12), ());
    p.expect("approve", (owner, op, 7i128, 80u32), ());
    p.grant(Some((7, 80, 4)));
    p.expect("transfer_from", (op, owner, owner, 3i128), ());
    p.event("transfer", &[owner, owner], 3i128);
    p.expect("balance", (owner,), 12i128);
    p.grant(Some((4, 80, 4)));
    p.expect("allowance", (owner, op), 4i128);
    p.reject("burn_from", (owner, owner, 1i128), 101);
    p.advance(81);
    p.expect("allowance", (owner, op), 0i128);
    p.reject("transfer_from", (op, owner, owner, 3i128), 101);
    p.expect("transfer_from", (op, owner, owner, 0i128), ());
    p.grant(Some((4, 80, 3)));
    p.expect("approve", (owner, op, 7i128, 85u32), ());
    p.expect("approve", (owner, op, 2i128, 85u32), ());
    p.grant(Some((2, 85, 4)));
}

fn delegated(p: Pair) {
    let owner = &p.cpu.owner;
    let op = &p.cpu.spender;
    let dest = Address::generate(&p.cpu.env);
    p.expect("allowance", (owner, op), 0i128);
    p.expect("transfer_from", (op, owner, &dest, 0i128), ());
    p.expect("burn_from", (op, owner, 0i128), ());
    p.grant(None);
    p.expect("approve", (owner, op, 40i128, 200u32), ());
    p.event(
        "approve",
        &[owner, op],
        Grant {
            amount: 40,
            live_until_ledger: 200,
        },
    );
    p.grant(Some((40, 200, 100)));
    p.expect("transfer_from", (op, owner, owner, 7i128), ());
    p.expect("balance", (owner,), ISSUE);
    p.expect("allowance", (owner, op), 33i128);
    p.expect("transfer_from", (op, owner, &dest, 8i128), ());
    p.event("transfer", &[owner, &dest], 8i128);
    p.expect("burn_from", (op, owner, 5i128), ());
    p.event("burn", &[owner], Units { amount: 5 });
    p.expect("balance", (owner,), ISSUE - 13);
    p.expect("balance", (&dest,), 8i128);
    p.grant(Some((20, 200, 100)));
    p.advance(200);
    p.expect("allowance", (owner, op), 20i128);
    p.expect("burn_from", (op, owner, 1i128), ());
    p.grant(Some((19, 200, 0)));
    p.advance(201);
    p.expect("allowance", (owner, op), 0i128);
    p.grant(None);
    p.reject("burn_from", (op, owner, 1i128), 101);

    // Logical expiry can precede physical expiry under the host minimum.
    p.expect("approve", (owner, op, 6i128, 201u32), ());
    p.expect("allowance", (owner, op), 6i128);
    p.advance(202);
    p.expect("allowance", (owner, op), 0i128);
    p.expect("burn_from", (op, owner, 0i128), ());
    p.grant(Some((6, 201, 3)));
    p.reject("transfer_from", (op, owner, &dest, 1i128), 101);
    p.expect("approve", (owner, op, 0i128, 0u32), ());
    p.grant(Some((0, 0, 3)));
    p.expect("approve", (owner, op, 9i128, 250u32), ());
    p.expect("transfer_from", (op, owner, &dest, 9i128), ());
    p.grant(Some((0, 250, 48)));
    p.reject("burn_from", (op, owner, 1i128), 101);
}

fn allowance_projections(p: Pair) {
    let owner = &p.cpu.owner;
    let op = &p.cpu.spender;
    let other = Address::generate(&p.cpu.env);

    // Distinct records with the same two addresses in opposite positions,
    // and absent entries sharing exactly one field with a live key.
    p.expect("approve", (owner, op, i128::MAX, 1_100u32), ());
    p.expect("approve", (op, owner, 37i128, 211u32), ());
    p.expect("allowance", (owner, &other), 0i128);
    p.expect("allowance", (&other, op), 0i128);
    p.expect("allowance", (op, owner), 37i128);
    p.expect("allowance", (owner, op), i128::MAX);
    p.expect("burn_from", (op, owner, 1i128), ());
    p.grant(Some((i128::MAX - 1, 1_100, 1_000)));

    // The spend crosses the signed 56-bit immediate boundary. A shorter
    // logical deadline cannot shorten an existing ledger entry's lifetime.
    let first_object = 1i128 << 55;
    p.expect("approve", (owner, op, first_object, 102u32), ());
    p.expect("allowance", (owner, op), first_object);
    p.expect("transfer_from", (op, owner, owner, 1i128), ());
    p.grant(Some((first_object - 1, 102, 1_000)));
    p.advance(102);
    p.expect("allowance", (owner, op), first_object - 1);
    p.advance(103);
    p.expect("allowance", (owner, op), 0i128);
    p.reject("burn_from", (op, owner, 1i128), 101);
    p.expect("transfer_from", (op, owner, &other, 0i128), ());
    p.grant(Some((first_object - 1, 102, 997)));
    p.expect("allowance", (op, owner), 37i128);
}

fn stored_fields(e: &Env, amount: Option<Val>, deadline: Option<Val>) -> Map<Val, Val> {
    let mut fields = Map::new(e);
    for (key, value) in [("amount", amount), ("live_until_ledger", deadline)] {
        if let Some(value) = value {
            fields.set(Symbol::new(e, key).into_val(e), value);
        }
    }
    fields
}

fn sparse_allowance(p: Pair) {
    let e = &p.cpu.env;
    let owner = &p.cpu.owner;
    let op = &p.cpu.spender;
    let amount = (1i128 << 111) + 23;
    // SDK 30 sparse unpacking selects symbols by name, even with unknown
    // fields before, between and after the required fields in wire order.
    let mut row = stored_fields(e, Some(amount.into_val(e)), Some(277u32.into_val(e)));
    for name in ["added", "expiry", "version"] {
        row.set(Symbol::new(e, name).into_val(e), 17u32.into_val(e));
    }
    p.seed_grant(row.clone().into_val(e));
    p.expect("allowance", (owner, op), amount);
    p.expect("burn_from", (op, owner, 0i128), ());
    p.raw_grant(row);
    p.grant(Some((amount, 277, 4)));
    p.expect("burn_from", (op, owner, 23i128), ());
    // A real write serializes just the two fields of the current record.
    p.raw_grant(Grant {
        amount: amount - 23,
        live_until_ledger: 277,
    });
    p.grant(Some((amount - 23, 277, 177)));
}

fn malformed_allowance(p: Pair) {
    let e = &p.cpu.env;
    let owner = &p.cpu.owner;
    let op = &p.cpu.spender;
    let amount = Some(71i128.into_val(e));
    let live = Some(190u32.into_val(e));
    let past = Some(99u32.into_val(e));
    let void = Val::VOID.to_val();
    let mut bad_key = stored_fields(e, amount, live);
    bad_key.set(1u32.into_val(e), 2u32.into_val(e));
    let mut renamed = stored_fields(e, amount, None);
    renamed.set(Symbol::new(e, "until").into_val(e), 190u32.into_val(e));
    for (case, raw) in [
        ("stored Void", void),
        ("bare amount", 71i128.into_val(e)),
        ("tuple", (71i128, 190u32).into_val(e)),
        ("missing amount", stored_fields(e, None, live).into_val(e)),
        (
            "missing deadline",
            stored_fields(e, amount, None).into_val(e),
        ),
        ("renamed deadline", renamed.into_val(e)),
        ("non-symbol key", bad_key.into_val(e)),
        (
            "unsigned amount",
            stored_fields(e, Some(71u128.into_val(e)), live).into_val(e),
        ),
        (
            "Void deadline",
            stored_fields(e, amount, Some(void)).into_val(e),
        ),
        (
            "wrong deadline tag",
            stored_fields(e, amount, Some(190i128.into_val(e))).into_val(e),
        ),
        // Decode the entire record before applying the expiry default.
        (
            "expired missing amount",
            stored_fields(e, None, past).into_val(e),
        ),
        (
            "expired Void amount",
            stored_fields(e, Some(void), past).into_val(e),
        ),
        (
            "expired wrong amount tag",
            stored_fields(e, Some(71u32.into_val(e)), past).into_val(e),
        ),
    ] {
        p.seed_grant(raw);
        // A present but undecodable entry must not select the absent-key
        // default. Host 30.0.1 try_call masks recoverable non-contract traps
        // as Context/InvalidAction. This compares that public result and
        // rollback, without asserting identical internal trap diagnostics.
        let rejected = Err(Error::from_type_and_code(
            ScErrorType::Context,
            ScErrorCode::InvalidAction,
        ));
        assert_eq!(p.call("allowance", (owner, op)), rejected, "{case}");
        assert_eq!(p.call("burn_from", (op, owner, 0i128)), rejected, "{case}");
        p.reject("transfer_from", (op, owner, op, -1i128), 103);
        p.raw_grant(raw);
    }
    // Replacement does not decode the previous entry.
    p.expect("approve", (owner, op, 19i128, 105u32), ());
    p.expect("allowance", (owner, op), 19i128);
}

fn failures(p: Pair) {
    let owner = &p.cpu.owner;
    let op = &p.cpu.spender;
    let max = p.cpu.env.ledger().max_live_until_ledger();
    p.reject("approve", (owner, op, 1i128, 99u32), 102);
    p.reject("approve", (owner, op, 0i128, max + 1), 102);
    p.reject("approve", (owner, op, -1i128, max + 1), 103);
    p.reject("transfer", (owner, op, i128::MIN), 103);
    p.reject("burn", (owner, ISSUE + 1), 100);
    p.expect("approve", (owner, op, ISSUE + 1, max), ());
    for (amount, code) in [(i128::MIN, 103), (ISSUE + 2, 101), (ISSUE + 1, 100)] {
        // Insufficient funds occurs after the allowance write and balance TTL bump.
        p.reject("transfer_from", (op, owner, op, amount), code);
        p.reject("burn_from", (op, owner, amount), code);
    }
    p.grant(Some((ISSUE + 1, max, max - 100)));
    p.balance_ttl(19_999);

    for host in [&p.cpu, &p.memory] {
        host.env.set_auths(&[]);
    }
    let e = &p.cpu.env;
    for (name, args) in [
        ("approve", (owner, op, 1i128, 150u32).into_val(e)),
        ("transfer", (owner, op, 1i128).into_val(e)),
        ("transfer_from", (op, owner, op, 1i128).into_val(e)),
        ("burn", (owner, 1i128).into_val(e)),
        ("burn_from", (op, owner, 1i128).into_val(e)),
    ] {
        let args: Vec<Val> = args;
        assert_eq!(
            p.call(name, args),
            Err(Error::from_type_and_code(
                ScErrorType::Context,
                ScErrorCode::InvalidAction
            )),
            "{name} requires authorization"
        );
    }

    // Seed otherwise unreachable states only for the two defensive errors.
    // A failed credit must undo both the debit and the delegated spend.
    for host in [&p.cpu, &p.memory] {
        let e = &host.env;
        e.mock_all_auths();
        e.as_contract(&host.id, || {
            e.storage()
                .persistent()
                .set(&(Symbol::new(e, "Balance"), &host.spender), &i128::MAX);
        });
    }
    p.reject("transfer", (owner, op, 1i128), 104);
    p.reject("transfer_from", (op, owner, op, 1i128), 104);
    p.expect("balance", (owner,), ISSUE);
    p.expect("balance", (op,), i128::MAX);
    p.expect("allowance", (owner, op), ISSUE + 1);
    for host in [&p.cpu, &p.memory] {
        host.env.as_contract(&host.id, || {
            host.env
                .storage()
                .instance()
                .remove(&(Symbol::new(&host.env, "Meta"),));
        });
    }
    for method in ["decimals", "name", "symbol"] {
        p.reject(method, (), 105);
    }
}

#[test]
#[ignore = "set SEP41_ARTIFACTS to the directory containing both verified Wasm files"]
fn both_compilation_modes_preserve_sep41_semantics_on_the_soroban_host() {
    let dir = PathBuf::from(std::env::var_os("SEP41_ARTIFACTS").expect("set SEP41_ARTIFACTS"));
    let cpu = std::fs::read(dir.join("cpu.wasm")).unwrap();
    let memory = std::fs::read(dir.join("memory.wasm")).unwrap();
    direct(Pair::new(&cpu, &memory));
    metadata::projections(Pair::new(&cpu, &memory));
    wide::routes(Pair::new(&cpu, &memory));
    wide::spending(Pair::new(&cpu, &memory));
    delegated_boundary(Pair::at(&cpu, &memory, 80));
    delegated(Pair::new(&cpu, &memory));
    failures(Pair::new(&cpu, &memory));
    allowance_projections(Pair::new(&cpu, &memory));
    sparse_allowance(Pair::new(&cpu, &memory));
    malformed_allowance(Pair::new(&cpu, &memory));
}
