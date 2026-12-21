use super::support::*;
use soroban_sdk::{contractclient, testutils::Address as _, Address, Env, String};

#[contractclient(name = "Greeting")]
pub trait GreetingApi {
    fn hello(e: Env) -> String;
}

#[contractclient(name = "Counter")]
pub trait CounterApi {
    fn get(e: Env) -> u32;
    fn increment(e: Env) -> u32;
    fn restricted_get(e: Env) -> u32;
    fn restricted_increment(e: Env) -> u32;
}

pub fn counter(e: &Env, owner: &Address) -> Address {
    e.register(COUNTER.as_slice(), (owner,))
}

#[test]
fn hello_returns_a_host_string() {
    let e = environment();
    let id = e.register(HELLO.as_slice(), ());
    assert_eq!(
        Greeting::new(&e, &id).hello(),
        String::from_str(&e, "Hello, World!")
    );
}

#[test]
fn the_public_counter_is_independent_of_the_owners_counter() {
    let e = environment();
    let id = counter(&e, &Address::generate(&e));
    let contract = Counter::new(&e, &id);
    assert_eq!(contract.get(), 0);
    assert_eq!(contract.increment(), 1);
    assert_eq!(contract.get(), 1);
    assert_eq!(contract.restricted_get(), 0);
}

#[test]
fn the_guarded_counter_requires_the_installed_owner() {
    let e = environment();
    let owner = Address::generate(&e);
    let id = counter(&e, &owner);
    let contract = Counter::new(&e, &id);
    e.mock_all_auths();
    assert_eq!(contract.restricted_increment(), 1);
    assert_eq!(e.auths().len(), 1);
    assert_eq!(e.auths()[0].0, owner);
    assert_eq!(contract.restricted_get(), 1);
    assert_eq!(contract.get(), 0);
}

#[test]
fn missing_authorization_preserves_the_guarded_counter() {
    let e = environment();
    let id = counter(&e, &Address::generate(&e));
    let contract = Counter::new(&e, &id);
    assert!(contract.try_restricted_increment().is_err());
    assert_eq!(contract.restricted_get(), 0);
}
