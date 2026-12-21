#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Limits;

#[contractimpl]
impl Limits {
    pub fn wraps(a: u128, b: u128) -> (u128, u128, u128) {
        (a.wrapping_add(b), a.wrapping_sub(b), a.wrapping_mul(b))
    }

    pub fn clamp(a: i64, b: i64) -> (i64, i64, i64) {
        (
            a.saturating_add(b),
            a.saturating_sub(b),
            a.saturating_mul(b),
        )
    }

    pub fn capped(a: u32, b: u32) -> (u32, u32, u32) {
        (
            a.saturating_add(b),
            a.saturating_sub(b),
            a.saturating_mul(b),
        )
    }

    pub fn flags(a: i32, b: i32) -> ((i32, bool), (i32, bool), (i32, bool)) {
        (
            a.overflowing_add(b),
            a.overflowing_sub(b),
            a.overflowing_mul(b),
        )
    }

    pub fn shifts(a: i32, by: u32) -> (i32, i32, (i32, bool), (i32, bool)) {
        (
            a.wrapping_shl(by),
            a.wrapping_shr(by),
            a.overflowing_shl(by),
            a.overflowing_shr(by),
        )
    }

    pub fn pow(a: u32, by: u32) -> u32 {
        a.pow(by)
    }

    pub fn power(a: i64, by: u32) -> (Option<i64>, i64, i64) {
        (a.checked_pow(by), a.wrapping_pow(by), a.saturating_pow(by))
    }

    pub fn bits(a: u32, b: u32) -> (u32, u32, u32, u32) {
        (a | b, a & b, a ^ b, !a)
    }

    pub fn rem(a: i32, b: i32) -> (Option<i32>, Option<i32>) {
        (a.checked_rem(b), a.checked_rem_euclid(b))
    }

    pub fn unsigned_power(a: u64, by: u32) -> (Option<u64>, u64, u64) {
        (a.checked_pow(by), a.wrapping_pow(by), a.saturating_pow(by))
    }

    pub fn signed_power(a: i32, by: u32) -> (Option<i32>, i32, i32) {
        (a.checked_pow(by), a.wrapping_pow(by), a.saturating_pow(by))
    }
}
