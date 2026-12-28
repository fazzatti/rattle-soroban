#![no_std]
extern crate alloc;
use alloc::collections::{binary_heap::PeekMut, btree_map::Entry, BTreeMap, BinaryHeap};
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Awards;

#[contractimpl]
impl Awards {
    pub fn ledger(id: u32, amount: u32) -> (u32, u32, u32) {
        let mut balances = BTreeMap::<u32, u32>::new();
        let request = balances.entry(id);
        let owner = *request.key();
        let first = *request.or_insert(amount);
        let current = balances.entry(id).and_modify(|x| *x ^= 3).or_default();
        (owner, first, *current)
    }

    pub fn pending(id: u32, amount: u32) -> (u32, u32) {
        let mut bids = BTreeMap::<u32, u32>::new();
        let mut calls = 0u32;
        let old = *bids.entry(id).or_insert_with_key(|key| {
            calls += 1;
            *key ^ amount
        });
        let next = bids.entry(id).or_insert_with(|| {
            calls += 10;
            amount
        });
        (old.wrapping_add(*next), calls)
    }

    pub fn revise(id: u32, amount: u32) -> (u32, u32, u32, u32) {
        let mut bids = BTreeMap::<u32, u32>::new();
        let mut bid = bids.entry(id).insert_entry(amount);
        let key = *bid.key();
        let before = *bid.get();
        *bid.get_mut() ^= 7;
        let prior = bid.insert(amount.wrapping_add(1));
        let removed = bid.remove_entry();
        (key, before, prior, removed.1)
    }

    pub fn claim(id: u32, fee: u32) -> u32 {
        let mut ledger = BTreeMap::from([(1u32, fee)]);
        match ledger.entry(id) {
            Entry::Occupied(v) => v.remove(),
            Entry::Vacant(v) => v.into_key(),
        }
    }

    pub fn credit(id: u32, amount: u32) -> u32 {
        let mut ledger = BTreeMap::from([(1u32, 5u32)]);
        let request = ledger.entry(id);
        match request {
            Entry::Occupied(v) => {
                let current = v.into_mut();
                *current ^= amount;
                *current
            }
            Entry::Vacant(v) => {
                let key = *v.key();
                let value = v.insert(key);
                *value ^= amount;
                *value
            }
        }
    }

    pub fn archive(id: u32, amount: u32) -> u32 {
        let mut ledger = BTreeMap::<u32, u32>::new();
        match ledger.entry(id) {
            Entry::Occupied(v) => v.remove(),
            Entry::Vacant(v) => {
                let saved = v.insert_entry(amount);
                *saved.get()
            }
        }
    }

    pub fn cancel(first: u32, second: u32, fee: u32) -> (u32, u32, u32) {
        let mut offers = BinaryHeap::from([first, second]);
        let mut best = offers.peek_mut().unwrap();
        let initial = *best;
        *best = fee;
        let removed = PeekMut::pop(best);
        (initial, removed, *offers.peek().unwrap())
    }
}
