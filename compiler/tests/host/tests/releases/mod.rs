use super::support::*;
use soroban_sdk::{
    contractclient,
    testutils::{Address as _, Ledger},
    vec, Address, BytesN, Env, String, Symbol, Val, Vec,
};
use std::sync::LazyLock;

#[contractclient(name = "Releases")]
pub trait Publishing {
    fn publish(e: Env, tag: String, hash: BytesN<32>);
    fn lookup(e: Env, tag: String) -> Option<BytesN<32>>;
    fn renew(e: Env, tag: String);
    fn deploy(e: Env, tag: String, salt: BytesN<32>, args: Vec<Val>) -> Address;
    fn follow(e: Env, owner: Address, tag: String);
}

static REGISTRY: LazyLock<std::vec::Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../fixtures/executable_refs.rt")));

#[test]
fn the_sdk_reads_a_rattle_published_tag_and_its_extended_ttl() {
    let e = environment();
    e.ledger().set_max_entry_ttl(100_000);
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let id = e.register(REGISTRY.as_slice(), (&admin,));
    let r = Releases::new(&e, &id);
    let tag = String::from_str(&e, "stable");
    let hash = e.deployer().upload_contract_wasm(HELLO.as_slice());
    assert_eq!(r.lookup(&tag), None);
    r.publish(&tag, &hash);
    assert_eq!(e.auths()[0].0, admin);
    assert_eq!(r.lookup(&tag), Some(hash.clone()));
    r.renew(&tag);
    e.as_contract(&id, || {
        assert_eq!(e.executable_refs().get(&tag), Some(hash));
        assert!(e.executable_refs().get_ttl(&tag) >= 40_000);
    });
}

#[test]
fn changing_one_shared_tag_updates_both_a_child_and_an_existing_subscriber() {
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let id = e.register(REGISTRY.as_slice(), (&admin,));
    let subscriber = e.register(REGISTRY.as_slice(), (&admin,));
    let publisher = Releases::new(&e, &id);
    let tag = String::from_str(&e, "stable");
    let salt = BytesN::from_array(&e, &[3; 32]);
    let args = Vec::new(&e);
    assert!(publisher.try_deploy(&tag, &salt, &args).is_err());
    publisher.publish(&tag, &e.deployer().upload_contract_wasm(HELLO.as_slice()));
    let child = publisher.deploy(&tag, &salt, &args);
    Releases::new(&e, &subscriber).follow(&id, &tag);
    let hello = Symbol::new(&e, "hello");
    assert_eq!(
        e.invoke_contract::<String>(&child, &hello, vec![&e]),
        String::from_str(&e, "Hello, World!")
    );
    assert_eq!(
        e.invoke_contract::<String>(&subscriber, &hello, vec![&e]),
        String::from_str(&e, "Hello, World!")
    );
    let revision = checked(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub fn hello()->String ensures {result=="Revision 2"} {"Revision 2"}"#,
    );
    publisher.publish(
        &tag,
        &e.deployer().upload_contract_wasm(revision.as_slice()),
    );
    assert_eq!(
        e.invoke_contract::<String>(&child, &hello, vec![&e]),
        String::from_str(&e, "Revision 2")
    );
    assert_eq!(
        e.invoke_contract::<String>(&subscriber, &hello, vec![&e]),
        String::from_str(&e, "Revision 2")
    );
}

#[test]
fn a_publisher_cannot_create_a_tag_without_the_registered_owners_authorization() {
    let e = environment();
    let admin = Address::generate(&e);
    let id = e.register(REGISTRY.as_slice(), (&admin,));
    let r = Releases::new(&e, &id);
    let tag = String::from_str(&e, "stable");
    let hash = e.deployer().upload_contract_wasm(HELLO.as_slice());
    e.set_auths(&[]);
    assert!(r.try_publish(&tag, &hash).is_err());
    assert_eq!(r.lookup(&tag), None);
}

#[test]
fn publishing_an_unknown_hash_does_not_replace_the_previous_release() {
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let id = e.register(REGISTRY.as_slice(), (&admin,));
    let r = Releases::new(&e, &id);
    let tag = String::from_str(&e, "stable");
    let hash = e.deployer().upload_contract_wasm(HELLO.as_slice());
    r.publish(&tag, &hash);
    assert!(r
        .try_publish(&tag, &BytesN::from_array(&e, &[57; 32]))
        .is_err());
    assert_eq!(r.lookup(&tag), Some(hash));
}
