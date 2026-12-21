use super::super::{native::hello::HelloWorldClient, support::*};
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    Address, String,
};
use std::sync::LazyLock;

mod api {
    include!(concat!(env!("OUT_DIR"), "/sdk_releases.rs"));
}
use api::RegistryClient;

static REGISTRY: LazyLock<Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../fixtures/sdk_releases.rt")));

#[test]
fn a_release_and_a_string_key_can_coexist_with_the_same_name() {
    let e = environment();
    e.mock_all_auths();
    e.ledger().set_max_entry_ttl(100_000);
    let owner = Address::generate(&e);
    let id = e.register(REGISTRY.as_slice(), (&owner,));
    let client = RegistryClient::new(&e, &id);
    let tag = String::from_str(&e, "current");
    let hash = e.deployer().upload_contract_wasm(HELLO.as_slice());
    assert_eq!(client.lookup(&tag), None);
    client.publish(&tag, &hash);
    assert_eq!(e.auths()[0].0, owner);
    assert_eq!(client.lookup(&tag), Some(hash.clone()));
    e.as_contract(&id, || {
        assert_eq!(e.executable_refs().get(&tag), Some(hash));
        assert!(e.executable_refs().get_ttl(&tag) >= 40000);
        assert_eq!(e.storage().persistent().get::<_, bool>(&tag), Some(true));
    });
}

#[test]
fn a_publisher_cannot_be_replaced_without_authorization() {
    let e = environment();
    let owner = Address::generate(&e);
    let id = e.register(REGISTRY.as_slice(), (&owner,));
    let client = RegistryClient::new(&e, &id);
    let tag = String::from_str(&e, "stable");
    let hash = e.deployer().upload_contract_wasm(HELLO.as_slice());
    assert!(client.try_publish(&tag, &hash).is_err());
    assert_eq!(client.lookup(&tag), None);
}

#[test]
fn sdk_code_can_publish_for_a_compiled_subscriber() {
    let e = environment();
    e.mock_all_auths();
    e.ledger().set_max_entry_ttl(100_000);
    let owner = Address::generate(&e);
    let publisher = e.register(api::Registry, (&owner,));
    let id = e.register(REGISTRY.as_slice(), (&owner,));
    let tag = String::from_str(&e, "stable");
    let hash = e.deployer().upload_contract_wasm(HELLO.as_slice());
    RegistryClient::new(&e, &publisher).publish(&tag, &hash);
    RegistryClient::new(&e, &id).follow(&publisher, &tag);
    assert_eq!(
        HelloWorldClient::new(&e, &id).hello(),
        String::from_str(&e, "Hello, World!")
    );
}

#[test]
fn a_direct_wasm_upgrade_applies_on_return() {
    let e = environment();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let id = e.register(REGISTRY.as_slice(), (&owner,));
    let hash = e.deployer().upload_contract_wasm(HELLO.as_slice());
    RegistryClient::new(&e, &id).upgrade(&hash);
    assert_eq!(e.auths()[0].0, owner);
    assert_eq!(
        HelloWorldClient::new(&e, &id).hello(),
        String::from_str(&e, "Hello, World!")
    );
}
