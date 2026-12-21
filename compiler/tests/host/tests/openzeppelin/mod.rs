//! Optional interoperability suite. The reference modules and generated
//! Rattle adapters stay in an external build directory.
mod accounts;
mod assets;
mod compliance;
mod confidential;
mod dispatch;
mod governance;
mod ports;
mod surface;
use super::{rwa::AssetClient, support::*, vault::VaultClient};
use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    contractclient, testutils::Address as _, token, Address, Bytes, BytesN, Env, String,
};
use std::{env, fs, path::PathBuf};
use surface::receipt;

fn directory(key: &str) -> PathBuf {
    PathBuf::from(env::var_os(key).expect("run make test-openzeppelin with OZ_WASM set"))
}

fn reference(contract: &str) -> Vec<u8> {
    fs::read(directory("RATTLE_CLIENT_FIXTURES").join(format!("{contract}.wasm"))).unwrap()
}

fn adapter(e: &Env, name: &str, target: &Address) -> Address {
    let bytes = fs::read(directory("RATTLE_ADAPTER_DIR").join(format!("{name}.wasm"))).unwrap();
    e.register(bytes.as_slice(), (target,))
}

#[contractclient(name = "PauseClient")]
pub trait Pause {
    fn increment(e: Env) -> i32;
    fn pause(e: Env, caller: Address);
    fn paused(e: Env) -> bool;
    fn unpause(e: Env, caller: Address);
}

#[test]
fn a_pause_in_the_reference_module_rejects_calls_from_the_adapter() {
    let e = environment();
    e.mock_all_auths_allowing_non_root_auth();
    let owner = Address::generate(&e);
    let target = e.register(reference("pausable_example").as_slice(), (&owner,));
    let id = adapter(&e, "pausable_example", &target);
    let c = PauseClient::new(&e, &id);
    assert_eq!(c.increment(), 1);
    receipt(&e, "pausable_example", &id, &target, "increment");
    c.pause(&owner);
    assert!(c.paused());
    assert!(c.try_increment().is_err());
    c.unpause(&owner);
    assert_eq!(c.increment(), 2);
}

#[contractclient(name = "OwnableClient")]
pub trait Ownable {
    fn get_owner(e: Env) -> Option<Address>;
    fn transfer_ownership(e: Env, new_owner: Address, live_until_ledger: u32);
    fn accept_ownership(e: Env);
    fn renounce_ownership(e: Env);
}

#[test]
fn two_step_handoff_and_renunciation_work_across_the_language_boundary() {
    let e = environment();
    e.mock_all_auths_allowing_non_root_auth();
    let owner = Address::generate(&e);
    let next = Address::generate(&e);
    let target = e.register(reference("ownable_example").as_slice(), (&owner,));
    let id = adapter(&e, "ownable_example", &target);
    let c = OwnableClient::new(&e, &id);
    c.transfer_ownership(&next, &140);
    assert_eq!(c.get_owner(), Some(owner));
    c.accept_ownership();
    assert_eq!(c.get_owner(), Some(next));
    receipt(&e, "ownable_example", &id, &target, "get_owner");
    c.renounce_ownership();
    assert_eq!(c.get_owner(), None);
}

#[contractclient(name = "SignerClient")]
pub trait Verifier {
    fn verify(e: Env, signature_payload: Bytes, key_data: BytesN<32>, sig_data: BytesN<64>)
        -> bool;
    fn canonicalize_key(e: Env, key_data: BytesN<32>) -> Bytes;
}

#[test]
fn an_ed25519_signature_round_trips_through_the_upstream_verifier() {
    let e = environment();
    let name = "multisig_ed25519_verifier_example";
    let target = e.register(reference(name).as_slice(), ());
    let id = adapter(&e, name, &target);
    let c = SignerClient::new(&e, &id);
    let signer = SigningKey::from_bytes(&[17; 32]);
    let data = [3u8; 32];
    let sig = BytesN::from_array(&e, &signer.sign(&data).to_bytes());
    let key = BytesN::from_array(&e, signer.verifying_key().as_bytes());
    assert_eq!(
        c.canonicalize_key(&key),
        Bytes::from_slice(&e, signer.verifying_key().as_bytes())
    );
    assert!(c.verify(&Bytes::from_slice(&e, &data), &key, &sig));
    receipt(&e, name, &id, &target, "verify");
}

#[test]
fn an_upstream_rwa_instance_is_readable_from_the_generated_rattle_client() {
    let e = environment();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let compliance = Address::generate(&e);
    let identity = Address::generate(&e);
    let label = String::from_str(&e, "Participation Unit");
    let ticker = String::from_str(&e, "UNIT");
    let name = "rwa_token_example";
    let addr = e.register(
        reference(name).as_slice(),
        (&label, &ticker, &admin, &manager, &compliance, &identity),
    );
    let id = adapter(&e, name, &addr);
    let c = AssetClient::new(&e, &id);
    assert_eq!(c.name(), label);
    receipt(&e, name, &id, &addr, "name");
    assert_eq!(c.symbol(), ticker);
    assert_eq!(c.decimals(), 7);
    assert_eq!(c.get_admin(), Some(admin));
    assert_eq!(c.compliance(), compliance);
    assert_eq!(c.identity_verifier(), identity);
    assert_eq!(c.total_supply(), 0);
    assert!(!c.paused());
}

#[test]
fn a_vault_adapter_executes_a_full_asset_round_trip_against_the_reference() {
    let e = environment();
    e.mock_all_auths_allowing_non_root_auth();
    let user = Address::generate(&e);
    let token = asset(&e, &user);
    let label = String::from_str(&e, "Savings");
    let ticker = String::from_str(&e, "SAVE");
    let name = "fungible_vault_example";
    let target = e.register(reference(name).as_slice(), (&label, &ticker, &token, 0u32));
    let id = adapter(&e, name, &target);
    let c = VaultClient::new(&e, &id);
    assert_eq!(c.query_asset(), token);
    assert_eq!(c.deposit(&500, &user, &user, &user), 500);
    receipt(&e, name, &id, &target, "deposit");
    assert_eq!(c.balance(&user), 500);
    assert_eq!(token::Client::new(&e, &token).balance(&target), 500);
    assert_eq!(c.redeem(&500, &user, &user, &user), 500);
    assert_eq!(c.total_assets(), 0);
    assert_eq!(token::Client::new(&e, &token).balance(&user), 100_000);
}

#[test]
fn the_rattle_and_reference_vault_agree_on_nonzero_offsets_and_donation_rounding() {
    let e = environment();
    e.mock_all_auths();
    let user = Address::generate(&e);
    let asset = asset(&e, &user);
    let rattle = scaled_vault(&e, &asset, 2);
    let reference = e.register(
        reference("fungible_vault_example").as_slice(),
        (
            String::from_str(&e, "Testnet Vault Share"),
            String::from_str(&e, "TVS"),
            &asset,
            2u32,
        ),
    );
    let a = VaultClient::new(&e, &rattle);
    let b = VaultClient::new(&e, &reference);
    assert_eq!(a.decimals(), b.decimals());
    assert_eq!(a.max_mint(&user), b.max_mint(&user));
    assert_eq!(a.max_deposit(&user), b.max_deposit(&user));
    assert_eq!(
        a.deposit(&99, &user, &user, &user),
        b.deposit(&99, &user, &user, &user)
    );
    let underlying = token::Client::new(&e, &asset);
    underlying.transfer(&user, &rattle, &9);
    underlying.transfer(&user, &reference, &9);
    assert_eq!(a.preview_deposit(&1), b.preview_deposit(&1));
    assert_eq!(a.preview_withdraw(&1), b.preview_withdraw(&1));
    assert_eq!(a.preview_mint(&92), b.preview_mint(&92));
    assert_eq!(a.preview_redeem(&92), b.preview_redeem(&92));
    assert_eq!(a.max_redeem(&user), b.max_redeem(&user));
    assert_eq!(a.max_withdraw(&user), b.max_withdraw(&user));
    assert_eq!(
        a.mint(&92, &user, &user, &user),
        b.mint(&92, &user, &user, &user)
    );
    assert_eq!(
        a.withdraw(&1, &user, &user, &user),
        b.withdraw(&1, &user, &user, &user)
    );
    assert_eq!(
        a.redeem(&900, &user, &user, &user),
        b.redeem(&900, &user, &user, &user)
    );
    assert_eq!(a.balance(&user), b.balance(&user));
    assert_eq!(a.total_supply(), b.total_supply());
    assert_eq!(a.total_assets(), b.total_assets());
}

#[test]
fn the_reference_token_can_use_the_rattle_identity_and_compliance_hooks() {
    use super::rwa::PolicyClient;
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let hooks = policy(&e, &admin, &manager);
    let id = e.register(
        reference("rwa_token_example").as_slice(),
        (
            String::from_str(&e, "Unit"),
            String::from_str(&e, "U"),
            &admin,
            &manager,
            &hooks,
            &hooks,
        ),
    );
    let policy = PolicyClient::new(&e, &hooks);
    policy.bind_token(&id, &admin);
    policy.set_eligibility(&alice, &1, &1200);
    let c = AssetClient::new(&e, &id);
    c.mint(&alice, &120, &manager);
    assert!(c.try_transfer(&alice, &bob, &50).is_err());
    assert_eq!(c.balance(&alice), 120);
    policy.set_eligibility(&bob, &1, &1200);
    c.transfer(&alice, &bob, &50);
    c.burn(&bob, &10, &manager);
    assert_eq!(c.balance(&bob), 40);
    assert_eq!(c.total_supply(), 110);
}

#[soroban_sdk::contracttype]
#[derive(Clone)]
pub enum ComplianceHook {
    Created,
    Transferred,
    Destroyed,
}

#[contractclient(name = "HooksClient")]
pub trait Hooks {
    fn register(
        e: Env,
        registry: Address,
        account: Address,
        identity: Address,
        country: u32,
        operator: Address,
    );
    fn lookup(e: Env, registry: Address, account: Address) -> Address;
    fn bind_token(e: Env, token: Address, operator: Address);
    fn add_module_to(e: Env, hook: ComplianceHook, module: Address, operator: Address);
    fn set_supply_limit(e: Env, token: Address, limit: i128, operator: Address);
    fn get_supply_count(e: Env, token: Address) -> i128;
    fn set_compliance_address(e: Env, token: Address, compliance: Address, operator: Address);
    fn mark_preset_completed(e: Env, token: Address, operator: Address);
}

#[test]
fn an_upstream_supply_module_can_veto_and_roll_back_a_rattle_mint() {
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let member = Address::generate(&e);
    let registry = e.register(
        reference("rwa_identity_registry_example").as_slice(),
        (&admin, &manager),
    );
    let topics = e.register(
        reference("rwa_claim_topics_and_issuers_example").as_slice(),
        (&admin, &manager),
    );
    let verifier = e.register(
        reference("rwa_identity_verifier_example").as_slice(),
        (&admin, &manager, &registry, &topics),
    );
    let identity = e.register(reference("rwa_identity_example").as_slice(), (&member,));
    let compliance = e.register(
        reference("rwa_compliance_example").as_slice(),
        (&admin, &manager),
    );
    let limit = e.register(
        reference("compliance_supply_limit").as_slice(),
        (&admin, &manager),
    );
    let token = with_policies(&e, &admin, &manager, &compliance, &verifier);
    let c = AssetClient::new(&e, &token);
    let access = HooksClient::new(&e, &registry);
    let modules = HooksClient::new(&e, &compliance);
    let cap = HooksClient::new(&e, &limit);
    access.bind_token(&token, &manager);
    modules.bind_token(&token, &manager);
    cap.set_compliance_address(&token, &compliance, &admin);
    cap.set_supply_limit(&token, &100, &manager);
    cap.mark_preset_completed(&token, &manager);
    modules.add_module_to(&ComplianceHook::Created, &limit, &manager);
    modules.add_module_to(&ComplianceHook::Destroyed, &limit, &manager);
    assert!(c.try_mint(&member, &80, &manager).is_err());
    let client = e.register(
        checked(include_str!("../../../fixtures/registry_client.rt")).as_slice(),
        (),
    );
    let enrollment = HooksClient::new(&e, &client);
    enrollment.register(&registry, &member, &identity, &32, &manager);
    assert_eq!(enrollment.lookup(&registry, &member), identity);
    c.mint(&member, &80, &manager);
    assert_eq!(cap.get_supply_count(&token), 80);
    assert!(c.try_mint(&member, &21, &manager).is_err());
    assert_eq!(c.total_supply(), 80);
    assert_eq!(c.balance(&member), 80);
    c.burn(&member, &20, &manager);
    assert_eq!(cap.get_supply_count(&token), 60);
    c.mint(&member, &40, &manager);
    assert_eq!(c.total_supply(), 100);
}

#[contractclient(name = "GovernorClient")]
pub trait Governor {
    fn propose(
        e: Env,
        id: u64,
        author: Address,
        target: Address,
        method: soroban_sdk::Symbol,
        args: soroban_sdk::Vec<soroban_sdk::Val>,
    );
    fn vote(e: Env, id: u64, voter: Address, support: bool);
    fn queue(e: Env, id: u64);
    fn execute(e: Env, id: u64) -> soroban_sdk::Val;
}

#[contractclient(name = "VoteTokenClient")]
pub trait VotingToken {
    fn mint(e: Env, to: Address, amount: i128);
    fn delegate(e: Env, account: Address, delegatee: Address);
    fn get_votes(e: Env, account: Address) -> u128;
}

#[test]
fn historical_votes_authorize_one_delayed_action_on_an_upstream_contract() {
    use soroban_sdk::{testutils::Ledger, IntoVal, Symbol};
    let e = environment();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let voter = Address::generate(&e);
    let token = e.register(reference("fungible_votes_example").as_slice(), (&owner,));
    let votes = VoteTokenClient::new(&e, &token);
    votes.mint(&voter, &100);
    votes.delegate(&voter, &voter);
    assert_eq!(votes.get_votes(&voter), 100);
    let governor = e.register(
        checked(include_str!("../../../fixtures/governance.rt")).as_slice(),
        (&token,),
    );
    let target = e.register(reference("pausable_example").as_slice(), (&governor,));
    let c = GovernorClient::new(&e, &governor);
    let action = PauseClient::new(&e, &target);
    e.ledger().set_sequence_number(110);
    c.propose(
        &1,
        &voter,
        &target,
        &Symbol::new(&e, "pause"),
        &(&governor,).into_val(&e),
    );
    assert!(c.try_vote(&1, &voter, &true).is_err());
    e.ledger().set_sequence_number(111);
    token::Client::new(&e, &token).transfer(&voter, &owner, &100);
    assert_eq!(votes.get_votes(&voter), 0);
    c.vote(&1, &voter, &true);
    assert!(c.try_vote(&1, &voter, &false).is_err());
    assert!(c.try_queue(&1).is_err());
    e.ledger().set_sequence_number(210);
    c.queue(&1);
    assert!(c.try_execute(&1).is_err());
    assert!(!action.paused());
    e.ledger().set_sequence_number(230);
    e.set_auths(&[]);
    c.execute(&1);
    assert!(action.paused());
    assert!(c.try_execute(&1).is_err());
}

#[test]
fn the_enumerable_collection_matches_reference_ownership_after_transfer_and_burn() {
    use super::collectible::{deploy, NftClient};
    let e = environment();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let recipient = Address::generate(&e);
    let original = e.register(
        reference("nft_enumerable_example").as_slice(),
        (
            String::from_str(&e, "ipfs://gallery/"),
            String::from_str(&e, "Gallery"),
            String::from_str(&e, "ART"),
            &owner,
        ),
    );
    let ours = deploy(&e, &owner);
    let upstream = NftClient::new(&e, &original);
    let collection = NftClient::new(&e, &ours);
    assert_eq!(collection.mint(&owner), upstream.mint(&owner));
    assert_eq!(collection.mint(&owner), upstream.mint(&owner));
    assert_eq!(collection.mint(&owner), upstream.mint(&owner));
    assert_eq!(collection.token_uri(&1), upstream.token_uri(&1));
    collection.transfer(&owner, &recipient, &1);
    upstream.transfer(&owner, &recipient, &1);
    assert_eq!(collection.owner_of(&1), upstream.owner_of(&1));
    assert_eq!(
        collection.get_owner_token_id(&owner, &1),
        upstream.get_owner_token_id(&owner, &1)
    );
    collection.burn(&owner, &0);
    upstream.burn(&owner, &0);
    assert_eq!(collection.total_supply(), upstream.total_supply());
    assert_eq!(collection.get_token_id(&0), upstream.get_token_id(&0));
    assert_eq!(collection.balance(&recipient), upstream.balance(&recipient));
    assert!(collection.try_owner_of(&0).is_err() && upstream.try_owner_of(&0).is_err());
}
