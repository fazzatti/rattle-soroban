#![no_std]
use soroban_sdk::{contract, contractimpl};

fn settle<T, F>(balance: T, mut charge: F) -> T
where
    F: FnMut(T) -> T,
{
    let first = charge(balance);
    charge(first)
}

fn preview<T>(balance: T, quote: impl FnOnce(T) -> T) -> T {
    quote(balance)
}

fn accepts<T, F: Fn(&T) -> bool>(value: &T, rule: F) -> bool {
    rule(value)
}

#[contract]
pub struct Transforms;

#[contractimpl]
impl Transforms {
    pub fn spend(balance: u32, fee: u32) -> u32 {
        let mut next = fee;
        settle(balance, |available| {
            let amount = next;
            next = next.saturating_add(1);
            available.saturating_sub(amount)
        })
    }

    pub fn snapshots(balance: u32) -> (u32, u32, u32) {
        let mut count = 0u32;
        let mut quote = move |value: u32| {
            count += 1;
            value.saturating_add(count)
        };
        let first = quote(balance);
        let copy = preview(balance, quote);
        let again = quote(balance);
        (first, copy, again)
    }

    pub fn eligible(balance: u32, minimum: u32) -> bool {
        accepts(&balance, |value| *value >= minimum)
    }
}
