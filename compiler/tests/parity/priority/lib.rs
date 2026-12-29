#![no_std]
extern crate alloc;
use alloc::collections::BinaryHeap;
use alloc::vec::Vec;
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Priority;

#[contractimpl]
impl Priority {
    pub fn dispatch(first: u32, second: u32) -> (u32, u32, bool) {
        let mut queue = BinaryHeap::new();
        queue.push(first);
        queue.push(second);
        let winner = queue.pop().unwrap();
        let next = *queue.peek().unwrap();
        queue.clear();
        (winner, next, queue.is_empty())
    }

    pub fn reticket(a: u32, b: u32, ticket: u32) -> (u32, u32, u32) {
        let mut jobs = BinaryHeap::from([a, b, 4]);
        if let Some(mut root) = jobs.peek_mut() {
            *root = ticket;
        }
        let order = jobs.as_slice();
        (order[0], order[1], order[2])
    }

    pub fn ranked(a: i32, b: i32, c: i32) -> (i32, i32, i32) {
        let bids = BinaryHeap::from([a, b, c]);
        let prices = bids.into_sorted_vec();
        (prices[0], prices[1], prices[2])
    }

    pub fn merge(a: u32, b: u32, c: u32) -> (u32, u32, u32, u32) {
        let mut active = BinaryHeap::from([a]);
        let mut batch = BinaryHeap::from([b, c]);
        active.append(&mut batch);
        let layout = active.into_vec();
        (layout[0], layout[1], layout[2], batch.len() as u32)
    }

    pub fn eligible(a: u32, b: u32, limit: u32) -> (u32, u32) {
        let mut bids = BinaryHeap::from([a, b]);
        bids.retain(|cost| *cost >= limit);
        let total = bids.iter().fold(0u32, |sum, b| sum.wrapping_add(*b));
        (bids.len() as u32, total)
    }

    pub fn settle(a: u32, b: u32) -> (u32, u32, bool) {
        let mut tickets = BinaryHeap::from([a, b]);
        let payout = tickets.drain().collect::<Vec<_>>();
        (payout[0], payout[1], tickets.is_empty())
    }

    pub fn reserve(extra: u32) -> (u32, u32, bool, bool) {
        let mut pending = BinaryHeap::<u32>::with_capacity(3);
        pending.reserve((extra % 9) as usize);
        pending.reserve_exact(6);
        let first = pending.capacity() as u32;
        let accepted = pending.try_reserve(8).is_ok();
        let failed = pending.try_reserve_exact(usize::MAX).is_err();
        pending.shrink_to(5);
        let second = pending.capacity() as u32;
        pending.shrink_to_fit();
        (first, second, accepted, failed && pending.capacity() == 0)
    }
}
