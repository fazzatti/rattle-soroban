#![no_std]
use core::num::{Saturating, Wrapping};
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Counters;

#[contractimpl]
impl Counters {
    /// Advance a ring sequence and a capped total by the same amount.
    pub fn advance(cursor: u32, step: u32) -> (u32, u32) {
        let mut ring = Wrapping(cursor);
        let mut total = Saturating(cursor);
        ring += Wrapping(step);
        total += step;
        (ring.0, total.0)
    }

    /// Charge a bounded allowance, leaving zero on exhaustion.
    pub fn charge(remaining: u64, rate: u64, units: u64) -> u64 {
        let cost = Saturating(rate) * Saturating(units);
        (Saturating(remaining) - cost).0
    }

    /// Classify a signed change and cap its magnitude and reversal.
    pub fn signal(delta: i32) -> (i32, i32, bool, bool, i32) {
        let d = Saturating(delta);
        (
            d.abs().0,
            d.signum().0,
            d.is_positive(),
            d.is_negative(),
            (-d).0,
        )
    }

    /// Summarize occupied and free slots in a fixed-width mask.
    pub fn slots(flags: u32) -> (u32, u32, u32, u32, bool) {
        let slots = Saturating(flags);
        (
            slots.count_ones(),
            slots.count_zeros(),
            slots.leading_zeros(),
            slots.trailing_zeros(),
            slots.is_power_of_two(),
        )
    }

    /// Read network and local counters, then write each in the opposite order.
    pub fn endian(network: u32, local: u32) -> (u32, u32) {
        let n = Saturating::<u32>::from_be(Saturating(network));
        let l = Saturating::<u32>::from_le(Saturating(local));
        (n.to_le().0, l.to_be().0)
    }

    /// Align a window in either direction and convert its byte order.
    pub fn align(mask: u32, by: u32) -> (u32, u32, u32) {
        let bits = Saturating(mask);
        (
            bits.rotate_left(by).0,
            bits.rotate_right(by).0,
            bits.swap_bytes().0,
        )
    }

    /// Compare slot allocations in two opposite numbering schemes.
    pub fn mirror(active: u32, allowed: u32) -> (u32, u32) {
        (
            (Saturating(active).reverse_bits() & Saturating(allowed)).0,
            (Wrapping(allowed).reverse_bits() & Wrapping(active)).0,
        )
    }

    /// Reserve space for a square grid, capping counts beyond the counter.
    pub fn square(side: u32) -> u32 {
        Saturating(side).pow(2).0
    }

    /// Show both signed division policies and the wrapping remainder.
    pub fn ratio(delta: i32, window: i32) -> (i32, i32, i32) {
        let d = Wrapping(delta);
        let w = Wrapping(window);
        (
            (d / w).0,
            (d % w).0,
            (Saturating(delta) / Saturating(window)).0,
        )
    }

    /// Saturating has ordinary signed remainder, including its overflow trap.
    pub fn remainder(delta: i32, window: i32) -> i32 {
        (Saturating(delta) % Saturating(window)).0
    }

    /// Shift a window with a count reduced modulo its bit width.
    pub fn shift(mask: u32, by: u32) -> (u32, u32) {
        let bits = Wrapping(mask);
        let amount = by as usize;
        ((bits << amount).0, (bits >> amount).0)
    }
}
