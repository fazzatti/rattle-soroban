//! Check the difference between a recoverable local error and a Soroban
//! invocation failure using the SDK host's committed state and error codes.
use rattle_soroban::{compile, verifier::verify};
use soroban_sdk::{contractclient, testutils::EnvTestConfig, vec, Address, Env, Error, Vec};
use std::sync::LazyLock;

#[contractclient(name = "Quotes")]
pub trait QuoteApi {
    fn reserve(e: Env, amount: u32) -> Result<u64, Error>;
    fn preview(e: Env, amount: u32) -> u32;
    fn uses(e: Env) -> u32;
    fn select(e: Env, values: Vec<u32>, index: u32) -> Option<u64>;
}

fn setup() -> (Env, Address) {
    static WASM: LazyLock<std::vec::Vec<u8>> = LazyLock::new(|| {
        let c = compile(include_str!("../../fixtures/fallible.rt"), true).unwrap();
        verify(&c.wasm, &c.checks.unwrap().contracts, None).unwrap();
        c.wasm
    });
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let id = e.register(WASM.as_slice(), ());
    (e, id)
}

#[test]
fn a_successful_operand_is_evaluated_once() {
    let (e, id) = setup();
    let quotes = Quotes::new(&e, &id);
    assert_eq!(quotes.reserve(&10), 30);
    assert_eq!(quotes.uses(), 1);
}

#[test]
fn a_propagated_error_preserves_the_contract_code_and_rolls_back_the_write() {
    let (e, id) = setup();
    let quotes = Quotes::new(&e, &id);
    assert_eq!(quotes.reserve(&10), 30);
    assert_eq!(
        quotes.try_reserve(&0),
        Err(Ok(Error::from_contract_error(5)))
    );
    assert_eq!(quotes.uses(), 1);
}

#[test]
fn overflow_returns_the_error_selected_by_ok_or() {
    let (e, id) = setup();
    let quotes = Quotes::new(&e, &id);
    assert_eq!(
        quotes.try_reserve(&1431655766),
        Err(Ok(Error::from_contract_error(8)))
    );
    assert_eq!(quotes.uses(), 0);
}

#[test]
fn a_private_error_can_be_matched_without_aborting_a_call() {
    let (e, id) = setup();
    assert_eq!(Quotes::new(&e, &id).preview(&0), 0);
}

#[test]
fn the_private_error_code_selects_the_correct_fallback() {
    let (e, id) = setup();
    assert_eq!(Quotes::new(&e, &id).preview(&u32::MAX), u32::MAX);
}

#[test]
fn absent_elements_propagate_none_without_trapping() {
    let (e, id) = setup();
    assert_eq!(Quotes::new(&e, &id).select(&vec![&e, 42], &1), None);
}

#[test]
fn an_optional_zero_is_widened_and_returned() {
    let (e, id) = setup();
    assert_eq!(Quotes::new(&e, &id).select(&vec![&e, 0], &0), Some(0));
}

#[contractclient(name = "Proxy")]
pub trait ProxyApi {
    fn direct(e: Env, service: Address, amount: u32) -> u64;
    fn forward(e: Env, service: Address, amount: u32) -> Result<u128, Error>;
    fn recover(e: Env, service: Address, amount: u32) -> u64;
}

fn proxy(e: &Env) -> Address {
    static PROXY: LazyLock<std::vec::Vec<u8>> = LazyLock::new(|| {
        let c = compile(include_str!("../../fixtures/fallible_client.rt"), true).unwrap();
        verify(&c.wasm, &c.checks.unwrap().contracts, None).unwrap();
        c.wasm
    });
    e.register(PROXY.as_slice(), ())
}

#[test]
fn an_ordinary_client_decodes_an_unwrapped_success() {
    let (e, service) = setup();
    assert_eq!(Proxy::new(&e, &proxy(&e)).direct(&service, &11), 33);
}

#[test]
fn a_fallible_client_invokes_the_service_only_once() {
    let (e, service) = setup();
    assert_eq!(Proxy::new(&e, &proxy(&e)).forward(&service, &19), 57);
    assert_eq!(Quotes::new(&e, &service).uses(), 1);
}

#[test]
fn forwarding_an_error_preserves_the_original_contract_error_code() {
    let (e, service) = setup();
    let result = Proxy::new(&e, &proxy(&e)).try_forward(&service, &0);
    assert_eq!(result, Err(Ok(Error::from_contract_error(5))));
    assert_eq!(Quotes::new(&e, &service).uses(), 0);
}

#[test]
fn a_recovered_failure_discards_writes_in_the_callee() {
    let (e, service) = setup();
    assert_eq!(Proxy::new(&e, &proxy(&e)).recover(&service, &u32::MAX), 0);
    assert_eq!(Quotes::new(&e, &service).uses(), 0);
}
