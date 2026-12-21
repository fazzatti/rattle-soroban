//! Compare verified checked operations with their native boundary values.
use rattle_soroban::{compile, verifier::verify};
use soroban_sdk::{contractclient, testutils::EnvTestConfig, Address, Env, I256, U256};
use std::sync::LazyLock;

#[contractclient(name = "MathClient")]
pub trait Arithmetic {
    fn debit(e: Env, n: u64, by: u64) -> Option<u64>;
    fn debit128(e: Env, n: u128, by: u128) -> Option<u128>;
    fn add128(e: Env, n: i128, by: i128) -> Option<i128>;
    fn divisor(e: Env, n: I256, d: I256) -> Option<I256>;
    fn mul(e: Env, n: U256, by: U256) -> Option<U256>;
    fn low(e: Env, n: U256) -> Option<u128>;
    fn shift(e: Env, n: u32, by: u32) -> Option<u32>;
}

fn contract() -> (Env, Address) {
    static WASM: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let c = compile(include_str!("../../fixtures/checked.rt"), true).unwrap();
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
fn small_unsigned_underflow_returns_none_without_trapping() {
    let (e, id) = contract();
    let c = MathClient::new(&e, &id);
    assert_eq!(c.debit(&0, &1), None);
    assert_eq!(c.debit(&u64::MAX, &u64::MAX), Some(0));
}

#[test]
fn large_unsigned_underflow_returns_none_without_trapping() {
    let (e, id) = contract();
    let c = MathClient::new(&e, &id);
    assert_eq!(c.debit128(&(u128::MAX - 1), &u128::MAX), None);
    assert_eq!(c.debit128(&u128::MAX, &0), Some(u128::MAX));
}

#[test]
fn signed_addition_returns_none_outside_both_bounds() {
    let (e, id) = contract();
    let c = MathClient::new(&e, &id);
    assert_eq!(c.add128(&i128::MAX, &1), None);
    assert_eq!(c.add128(&i128::MIN, &-1), None);
    assert_eq!(c.add128(&i128::MIN, &i128::MAX), Some(-1));
}

#[test]
fn signed_division_handles_extreme_and_zero_denominators() {
    let (e, id) = contract();
    let c = MathClient::new(&e, &id);
    let min = I256::from_parts(&e, i64::MIN, 0, 0, 0);
    assert_eq!(c.divisor(&min, &I256::from_i32(&e, -1)), None);
    assert_eq!(c.divisor(&min, &I256::from_i32(&e, 0)), None);
    assert_eq!(c.divisor(&min, &I256::from_i32(&e, 1)), Some(min));
}

#[test]
fn large_unsigned_products_do_not_wrap() {
    let (e, id) = contract();
    let c = MathClient::new(&e, &id);
    let n = U256::from_parts(&e, 0, 1, 0, 0);
    assert_eq!(c.mul(&n, &n), None);
    assert_eq!(c.mul(&n, &U256::from_u32(&e, 1)), Some(n));
}

#[test]
fn high_words_prevent_a_lossy_narrowing_conversion() {
    let (e, id) = contract();
    let c = MathClient::new(&e, &id);
    assert_eq!(c.low(&U256::from_parts(&e, 0, 1, 0, 0)), None);
    assert_eq!(c.low(&U256::from_u128(&e, u128::MAX)), Some(u128::MAX));
}

#[test]
fn checked_shifts_validate_the_count_and_discard_high_bits() {
    let (e, id) = contract();
    let c = MathClient::new(&e, &id);
    assert_eq!(c.shift(&1, &32), None);
    assert_eq!(c.shift(&2, &31), Some(0));
    assert_eq!(c.shift(&1, &31), Some(1 << 31));
}
