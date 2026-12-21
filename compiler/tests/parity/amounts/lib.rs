#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Amounts;

#[contractimpl]
impl Amounts {
    pub fn debit(balance: i128, amount: i128) -> i128 {
        assert!(amount >= 0 && amount <= balance);
        balance - amount
    }

    pub fn credit(balance: i128, amount: i128) -> i128 {
        assert!(amount >= 0 && balance >= 0);
        balance + amount
    }

    pub fn unsigned(a: u128, b: u128) -> (Option<u128>, Option<u128>, Option<u128>) {
        (a.checked_add(b), a.checked_sub(b), a.checked_mul(b))
    }

    pub fn mask(a: i128, b: i128, by: u32) -> (i128, i128, i128, i128, i128) {
        (a & b, a | b, a ^ b, a.wrapping_shl(by), a.wrapping_shr(by))
    }

    pub fn magnitude(a: u128, by: u32) -> (Option<u128>, Option<u128>) {
        (a.checked_shl(by), a.checked_shr(by))
    }

    pub fn scale(a: i128, b: i128) -> (Option<i128>, i128, i128) {
        (a.checked_mul(b), a.wrapping_mul(b), a.saturating_mul(b))
    }

    pub fn compound(a: i128, by: u32) -> (Option<i128>, i128) {
        (a.checked_pow(by), a.wrapping_pow(by))
    }

    pub fn unsigned_power(a: u128, by: u32) -> (Option<u128>, u128) {
        (a.checked_pow(by), a.wrapping_pow(by))
    }

    pub fn quotient(a: u128, b: u128) -> u128 {
        a / b
    }

    pub fn remainder(a: u128, b: u128) -> u128 {
        a % b
    }
}
