#![no_std]
extern crate alloc;
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Assembly;

#[contractimpl]
impl Assembly {
    pub fn rank(a: u32, b: u32, c: u32) -> (u32, u32, u32) {
        let mut bids = [a, b, c];
        bids.sort();
        (bids[0], bids[1], bids[2])
    }

    pub fn by_fee(a: u32, b: u32, c: u32) -> (u32, u32, u32) {
        let mut orders = [a, b, c];
        orders.sort_by(|x, y| {
            let left = *x % 7;
            let right = *y % 7;
            right.cmp(&left)
        });
        (orders[0], orders[1], orders[2])
    }

    pub fn tickets(a: u32, b: u32, c: u32) -> (u32, u32, u32) {
        let mut line = [a, b, c];
        line.sort_by_key(|x| *x % 3);
        (line[0], line[1], line[2])
    }

    pub fn cached(a: u32, b: u32, c: u32) -> (u32, u32, u32, u32) {
        let mut line = [a, b, c];
        let mut calls = 0u32;
        line.sort_by_cached_key(|x| {
            calls += 1;
            *x % 5
        });
        (line[0], line[1], line[2], calls)
    }

    pub fn packet(a: u32, b: u32) -> (u32, u32, u32) {
        let fragments = [[a, 1], [b, 2]];
        let data = fragments.concat();
        (data[0], data[2], data.len() as u32)
    }

    pub fn frame(a: u32, b: u32, marker: u32) -> (u32, u32, u32) {
        let fragments = [[a], [b]];
        let data = fragments.join(&marker);
        (data[0], data[1], data[2])
    }

    pub fn legacy(a: u32, b: u32, marker: u32) -> (u32, u32, u32) {
        let fragments = [[a], [b]];
        #[expect(
            deprecated,
            reason = "Exercise the pinned legacy spelling of slice::join"
        )]
        let data = fragments.connect(&marker);
        (data[0], data[1], data[2])
    }

    pub fn copies(ticket: u32, n: u32) -> (u32, u32, u32) {
        let seed = [ticket, 1];
        let mut labels = seed.repeat((n % 5 + 1) as usize);
        labels[0] = 0;
        (seed[0], labels[labels.len() - 2], labels.capacity() as u32)
    }

    pub fn lower(lead: u32, tail: u32) -> (u32, u32, u32) {
        let raw = [lead as u8, tail as u8];
        let key = raw.to_ascii_lowercase();
        (key[0] as u32, key[1] as u32, raw[0] as u32)
    }

    pub fn upper(lead: u32, tail: u32) -> (u32, u32, u32) {
        let raw = [lead as u8, tail as u8];
        let key = raw.to_ascii_uppercase();
        (key[0] as u32, key[1] as u32, raw[1] as u32)
    }
}
