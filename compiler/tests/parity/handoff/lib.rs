#![no_std]
extern crate alloc;
use alloc::collections::LinkedList;
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Handoff;

#[contractimpl]
impl Handoff {
    pub fn route(ticket: u32, rush: u32) -> (u32, u32, u32, bool) {
        let mut jobs = LinkedList::new();
        jobs.push_back(ticket);
        jobs.push_front(rush);
        jobs.push_back(ticket.wrapping_add(1));
        let first = jobs.pop_front().unwrap();
        let last = jobs.pop_back().unwrap();
        let left = *jobs.front().unwrap();
        jobs.clear();
        (first, last, left, jobs.is_empty())
    }

    pub fn revise(start: u32, end: u32) -> (u32, u32, u32) {
        let mut work = LinkedList::from([start]);
        *work.push_front_mut(end) ^= 3;
        *work.push_back_mut(start) ^= 7;
        *work.front_mut().unwrap() ^= 1;
        *work.back_mut().unwrap() ^= 2;
        (
            *work.front().unwrap(),
            *work.back().unwrap(),
            work.len() as u32,
        )
    }

    pub fn split(ticket: u32, at: u32) -> (u32, u32, u32, u32) {
        let mut pending = LinkedList::from([ticket, 3, 7, 11]);
        let mut next = pending.split_off((at % 5) as usize);
        let carried = next.len() as u32;
        next.append(&mut pending);
        (
            *next.front().unwrap(),
            *next.back().unwrap(),
            carried,
            pending.len() as u32,
        )
    }

    pub fn debit(a: u32, b: u32) -> (u32, u32) {
        let mut charges = LinkedList::from([a, b]);
        let mut total = 0u32;
        for amount in charges.iter_mut() {
            total = total.wrapping_add(*amount);
            *amount = total;
        }
        let audit = charges
            .iter()
            .rev()
            .fold(0u32, |n, v| n.wrapping_mul(31).wrapping_add(*v));
        (total, audit)
    }

    pub fn hold(a: u32, b: u32, limit: u32) -> (u32, u32, u32) {
        let mut invoices = LinkedList::from([a, b]);
        let held = invoices
            .extract_if(|v| *v > limit)
            .collect::<LinkedList<_>>();
        (
            held.len() as u32,
            held.front().copied().unwrap_or(0),
            invoices.back().copied().unwrap_or(0),
        )
    }

    pub fn listed(a: u32, b: u32, ticket: u32) -> bool {
        let pending = LinkedList::from([a, b]);
        pending.contains(&ticket)
    }
}
