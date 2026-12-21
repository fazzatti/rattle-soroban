#![no_std]
use soroban_sdk::{contract, contractimpl, Env, Val, I256, U256};

#[contract]
pub struct Wide;

#[contractimpl]
impl Wide {
    pub fn signed(a: I256, b: I256) -> (I256, I256, I256, I256, I256) {
        (a.add(&b), a.sub(&b), a.mul(&b), a.div(&b), a.rem_euclid(&b))
    }

    pub fn unsigned(a: U256, b: U256) -> (U256, U256, U256, U256, U256) {
        (a.add(&b), a.sub(&b), a.mul(&b), a.div(&b), a.rem_euclid(&b))
    }

    pub fn signed_checked(
        a: I256,
        b: I256,
    ) -> (
        Option<I256>,
        Option<I256>,
        Option<I256>,
        Option<I256>,
        Option<I256>,
    ) {
        (
            a.checked_add(&b),
            a.checked_sub(&b),
            a.checked_mul(&b),
            a.checked_div(&b),
            a.checked_rem_euclid(&b),
        )
    }

    pub fn unsigned_checked(
        a: U256,
        b: U256,
    ) -> (
        Option<U256>,
        Option<U256>,
        Option<U256>,
        Option<U256>,
        Option<U256>,
    ) {
        (
            a.checked_add(&b),
            a.checked_sub(&b),
            a.checked_mul(&b),
            a.checked_div(&b),
            a.checked_rem_euclid(&b),
        )
    }

    pub fn signed_scale(a: I256, n: u32) -> (I256, I256, I256) {
        (a.shl(n), a.shr(n), a.pow(n))
    }

    pub fn unsigned_scale(a: U256, n: u32) -> (U256, U256, U256) {
        (a.shl(n), a.shr(n), a.pow(n))
    }

    pub fn signed_option(a: I256, n: u32) -> (Option<I256>, Option<I256>, Option<I256>) {
        (a.checked_shl(n), a.checked_shr(n), a.checked_pow(n))
    }

    pub fn unsigned_option(a: U256, n: u32) -> (Option<U256>, Option<U256>, Option<U256>) {
        (a.checked_shl(n), a.checked_shr(n), a.checked_pow(n))
    }

    pub fn signed_words(env: Env, v: i128) -> (I256, I256, I256, I256, I256) {
        (
            I256::from_i128(&env, v),
            I256::from_i32(&env, -8),
            I256::from_parts(&env, -3, 5, 7, 9),
            I256::min_value(&env),
            I256::max_value(&env),
        )
    }

    pub fn unsigned_words(env: Env, v: u128) -> (U256, U256, U256, U256, U256) {
        (
            U256::from_u128(&env, v),
            U256::from_u32(&env, 8),
            U256::from_parts(&env, 3, 5, 7, 9),
            U256::min_value(&env),
            U256::max_value(&env),
        )
    }

    pub fn signed_bytes(env: Env, v: I256) -> (I256, Option<i128>) {
        (I256::from_be_bytes(&env, &v.to_be_bytes()), v.to_i128())
    }

    pub fn unsigned_bytes(env: Env, v: U256) -> (U256, Option<u128>) {
        (U256::from_be_bytes(&env, &v.to_be_bytes()), v.to_u128())
    }

    pub fn signed_value(v: I256) -> (u32, Val, Val, Val) {
        (
            v.env().ledger().sequence(),
            v.to_val(),
            *v.as_val(),
            v.to_val_type().to_val(),
        )
    }

    pub fn unsigned_value(v: U256) -> (u32, Val, Val, Val) {
        (
            v.env().ledger().sequence(),
            v.to_val(),
            *v.as_val(),
            v.to_val_type().to_val(),
        )
    }
}
