#![no_std]
use core::ops::RangeInclusive;
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Windows;

#[contractimpl]
impl Windows {
    /// Compare half-open and inclusive gates before consuming a ticket.
    pub fn gates(low: u32, high: u32, ticket: u32) -> (bool, bool, bool, bool) {
        let normal = low..high;
        let grace = RangeInclusive::new(low, high);
        (
            normal.contains(&ticket),
            grace.contains(&ticket),
            normal.is_empty(),
            grace.is_empty(),
        )
    }

    /// Check the independent rules for a minimum, a cutoff and a final day.
    pub fn cutoff(limit: u32, day: u32) -> (bool, bool, bool) {
        let current = limit..;
        let before = ..limit;
        let through = ..=limit;
        (
            current.contains(&day),
            before.contains(&day),
            through.contains(&day),
        )
    }

    /// Take the first and last remaining seats, even at the maximum number.
    pub fn seats(first: u32, last: u32) -> (u32, u32, bool, bool) {
        let input = first..=last;
        let mut seats = *input.start()..=*input.end();
        let (a, b) = input.into_inner();
        let booked = seats.next().is_some();
        let returned = seats.next_back().is_some();
        (a, b, booked, returned)
    }

    /// Edit the next ticket and consume it only when accepted.
    pub fn reserve(priority: u32, standard: u32, cap: u32) -> (u32, u32, u32) {
        let mut pending = [priority, standard].into_iter().peekable();
        let preview = pending.peek().copied().unwrap();
        if let Some(ticket) = pending.peek_mut() {
            *ticket = ticket.saturating_add(1);
        }
        let approved = pending.next_if(|&ticket| ticket <= cap).unwrap_or(0);
        let count = pending.len() as u32;
        let next = pending.next_if_eq(&standard).unwrap_or(0);
        (preview, approved.wrapping_add(next), count)
    }

    /// Decline a fee by returning an adjusted ticket for the next attempt.
    pub fn fees(input: u32, fee: u32) -> (u32, u32, u32) {
        let mut pending = [input].into_iter().peekable();
        let first: Option<u32> = pending.next_if_map(|ticket| {
            if ticket >= fee {
                Ok(ticket - fee)
            } else {
                Err(ticket.saturating_add(2))
            }
        });
        let retry: Option<u32> = pending.next_if_map_mut(|ticket| {
            *ticket = ticket.saturating_add(1);
            ticket.checked_sub(fee)
        });
        (
            first.unwrap_or(0),
            retry.unwrap_or(0),
            pending.next().unwrap_or(0),
        )
    }
}
