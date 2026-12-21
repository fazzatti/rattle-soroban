#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Arithmetic;

#[contractimpl]
impl Arithmetic {
    pub fn remainder(a: i64, b: i64) -> i64 {
        a % b
    }

    pub fn low(a: u64) -> u32 {
        a as u32
    }

    pub fn shift(a: u32, by: u32) -> Option<u32> {
        a.checked_shl(by)
    }

    pub fn euclid(a: i64, b: i64) -> i64 {
        a.rem_euclid(b)
    }

    pub fn rem128(a: i128, b: i128) -> Option<i128> {
        a.checked_rem(b)
    }

    pub fn signed(a: i128) -> (u32, i32, u64, i64, u128) {
        (a as u32, a as i32, a as u64, a as i64, a as u128)
    }

    pub fn widen(a: i32) -> (u32, u64, u128, i128) {
        (a as u32, a as u64, a as u128, a as i128)
    }

    pub fn unsigned(a: u128) -> (i32, i64, i128, u64) {
        (a as i32, a as i64, a as i128, a as u64)
    }

    pub fn shifts(a: i128, by: u32) -> (Option<i128>, Option<i128>) {
        (a.checked_shl(by), a.checked_shr(by))
    }

    pub fn checked(a: i128, b: i128) -> (Option<i128>, Option<i128>, Option<i128>, Option<i128>) {
        (
            a.checked_add(b),
            a.checked_sub(b),
            a.checked_mul(b),
            a.checked_div(b),
        )
    }

    pub fn div32(a: i32, b: i32) -> i32 {
        a / b
    }

    pub fn add64(a: u64, b: u64) -> u64 {
        a + b
    }
}
