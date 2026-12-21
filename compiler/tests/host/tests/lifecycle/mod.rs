//! Install and replace the real guest executable in the Stellar SDK host.
use super::support::*;
use soroban_sdk::{
    contractclient, testutils::Address as _, vec, Address, BytesN, Env, IntoVal, Symbol, Val, Vec,
};
use std::sync::LazyLock;

#[contractclient(name = "ControlClient")]
pub trait Controller {
    fn propose(e: Env, next: Address, until: u32);
    fn accept(e: Env);
    fn grant_role(e: Env, who: Address, role: Symbol);
    fn revoke_role(e: Env, who: Address, role: Symbol);
    fn pause(e: Env, actor: Address, flag: bool);
    fn upgrade(e: Env, hash: BytesN<32>);
    fn deploy_child(e: Env, hash: BytesN<32>, salt: BytesN<32>, args: Vec<Val>) -> Address;
}

#[contractclient(name = "V2Client")]
pub trait Migrated {
    fn owner(e: Env) -> Address;
    fn migrate(e: Env, who: Address, role: Symbol) -> u32;
    fn has_role(e: Env, who: Address, role: Symbol) -> bool;
}

static V1: LazyLock<std::vec::Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../fixtures/control.rt")));
static V2: LazyLock<std::vec::Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../fixtures/migration.rt")));

#[test]
fn the_new_owner_can_upgrade_and_migrate_one_role_at_a_time() {
    let e = environment();
    e.mock_all_auths();
    let first = Address::generate(&e);
    let next = Address::generate(&e);
    let id = e.register(V1.as_slice(), (&first,));
    let old = ControlClient::new(&e, &id);
    let role = Symbol::new(&e, "operator");
    old.grant_role(&first, &role);
    old.grant_role(&next, &role);
    old.propose(&next, &150);
    assert_eq!(e.auths()[0].0, first);
    old.accept();
    assert_eq!(e.auths()[0].0, next);
    assert!(old.try_accept().is_err());
    let hash = e.deployer().upload_contract_wasm(V2.as_slice());
    old.upgrade(&hash);
    assert_eq!(e.auths()[0].0, next);
    let new = V2Client::new(&e, &id);
    assert_eq!(new.owner(), next);
    assert!(new.has_role(&first, &role));
    assert_eq!(new.migrate(&first, &role), 100);
    assert!(new.has_role(&first, &role));
    assert!(new.try_migrate(&first, &role).is_err());
    assert!(new.has_role(&next, &role));
    assert_eq!(new.migrate(&next, &role), 100);
}

#[test]
fn pausing_prevents_an_upgrade_and_revocation_removes_the_pause_role() {
    let e = environment();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let officer = Address::generate(&e);
    let id = e.register(V1.as_slice(), (&owner,));
    let c = ControlClient::new(&e, &id);
    let role = Symbol::new(&e, "pauser");
    assert!(c.try_pause(&officer, &true).is_err());
    c.grant_role(&officer, &role);
    c.pause(&officer, &true);
    let hash = e.deployer().upload_contract_wasm(V2.as_slice());
    assert!(c.try_upgrade(&hash).is_err());
    c.pause(&officer, &false);
    c.revoke_role(&officer, &role);
    assert!(c.try_pause(&officer, &true).is_err());
    c.upgrade(&hash);
    assert!(!V2Client::new(&e, &id).has_role(&officer, &role));
}

#[test]
fn a_factory_binds_the_salt_and_passes_constructor_arguments_to_its_child() {
    let e = environment();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let child_owner = Address::generate(&e);
    let id = e.register(V1.as_slice(), (&owner,));
    let factory = ControlClient::new(&e, &id);
    let salt = BytesN::from_array(&e, &[9; 32]);
    let hash = e.deployer().upload_contract_wasm(V1.as_slice());
    let args = vec![&e, child_owner.into_val(&e)];
    let child = factory.deploy_child(&hash, &salt, &args);
    assert_eq!(
        child,
        e.deployer()
            .with_address(id, salt.clone())
            .deployed_address()
    );
    assert!(factory.try_deploy_child(&hash, &salt, &args).is_err());
    let client = ControlClient::new(&e, &child);
    client.propose(&owner, &155);
    assert_eq!(e.auths()[0].0, child_owner);
}

#[test]
fn an_unauthorized_upgrade_leaves_the_first_version_active() {
    let e = environment();
    let owner = Address::generate(&e);
    let id = e.register(V1.as_slice(), (&owner,));
    let c = ControlClient::new(&e, &id);
    let hash = e.deployer().upload_contract_wasm(V2.as_slice());
    assert!(c.try_upgrade(&hash).is_err());
    e.mock_all_auths();
    c.propose(&Address::generate(&e), &125);
    assert_eq!(e.auths()[0].0, owner);
}
