#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Words;

#[contractimpl]
impl Words {
    pub fn signed(
        a: i64,
        b: i64,
    ) -> (
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
    ) {
        (
            a.checked_add(b),
            a.checked_sub(b),
            a.checked_mul(b),
            a.checked_div(b),
            a.checked_rem(b),
            a.checked_rem_euclid(b),
        )
    }

    pub fn unsigned(
        a: u64,
        b: u64,
    ) -> (
        Option<u64>,
        Option<u64>,
        Option<u64>,
        Option<u64>,
        Option<u64>,
    ) {
        (
            a.checked_add(b),
            a.checked_sub(b),
            a.checked_mul(b),
            a.checked_div(b),
            a.checked_rem(b),
        )
    }

    pub fn wrapping(a: i64, b: i64) -> (i64, i64, i64) {
        (a.wrapping_add(b), a.wrapping_sub(b), a.wrapping_mul(b))
    }

    pub fn mask(a: i64, b: i64, by: u32) -> (i64, i64, i64, Option<i64>, Option<i64>) {
        (a & b, a | b, a ^ b, a.checked_shl(by), a.checked_shr(by))
    }

    pub fn up(a: u64, by: u32) -> (u64, u64, Option<u64>) {
        (a.wrapping_shl(by), a.wrapping_shr(by), a.checked_pow(by))
    }

    pub fn elapsed(a: u64, b: u64) -> u64 {
        a - b
    }

    pub fn product(a: i64, b: i64) -> i64 {
        a * b
    }
}
