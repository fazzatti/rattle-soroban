#![no_std]
use core::num::{NonZero, NonZeroI32, NonZeroI64, NonZeroU32, NonZeroU64};
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Divisors;

#[contractimpl]
impl Divisors {
    /// Return each member's share and the number of undistributed units.
    pub fn split(total: u64, members: u32) -> (u64, u64) {
        let count = NonZeroU32::new(members).unwrap();
        let divisor = NonZeroU64::from(count);
        (total / divisor, total % divisor)
    }

    /// Plan only nonempty batches with a positive capacity.
    pub fn batches(items: u32, capacity: u32) -> Option<u32> {
        let limit = NonZeroU32::new(capacity)?;
        let count = NonZero::new(items)?;
        Some(count.div_ceil(limit).get())
    }

    /// Accept only positive lot sizes that fit a 32-bit order.
    pub fn lot(units: u64) -> Option<u32> {
        let size = NonZero::<u64>::new(units)?;
        let lot = NonZeroU32::try_from(size).ok()?;
        Some(lot.get())
    }

    /// Reject both a zero adjustment and an unrepresentable reversal.
    pub fn reverse(delta: i64) -> Option<i64> {
        let change = NonZeroI64::new(delta)?;
        Some(change.checked_neg()?.get())
    }

    /// Count occupied slots and locate the outermost bits of a nonempty mask.
    pub fn mask(flags: u32) -> (u32, u32, u32, bool, i32) {
        let bits = NonZeroU32::new(flags).unwrap();
        (
            bits.leading_zeros(),
            bits.trailing_zeros(),
            bits.count_ones().get(),
            bits.is_power_of_two(),
            bits.cast_signed().get(),
        )
    }

    /// Estimate storage, binary and decimal depth, square grid width and a midpoint target.
    pub fn capacity(units: u32, goal: u32) -> (Option<u32>, u32, u32, u32, u32) {
        let size = NonZeroU32::new(units).unwrap();
        let target = NonZeroU32::new(goal).unwrap();
        (
            size.checked_next_power_of_two().map(NonZeroU32::get),
            size.ilog2(),
            size.ilog10(),
            size.isqrt().get(),
            size.midpoint(target).get(),
        )
    }

    /// Show the exact total when it fits, alongside a capped display value.
    pub fn quote(price: u32, count: u32, fee: u32) -> (Option<u32>, u32) {
        let unit = NonZeroU32::new(price).unwrap();
        let quantity = NonZeroU32::new(count).unwrap();
        let exact = match unit.checked_mul(quantity) {
            Some(subtotal) => subtotal.checked_add(fee).map(NonZeroU32::get),
            None => None,
        };
        let capped = unit.saturating_mul(quantity).saturating_add(fee);
        (exact, capped.get())
    }

    /// Report how many slots fit in a square layout, with an explicit cap.
    pub fn square(side: u32) -> (Option<u32>, u32) {
        let width = NonZeroU32::new(side).unwrap();
        (
            width.checked_pow(2).map(NonZeroU32::get),
            width.saturating_pow(2).get(),
        )
    }

    /// Compare magnitude policies for adjustments, including the most negative word.
    pub fn magnitude(delta: i32) -> (Option<i32>, i32, bool, i32, i32, u32) {
        let change = NonZeroI32::new(delta).unwrap();
        let (amount, overflow) = change.overflowing_abs();
        (
            change.checked_abs().map(NonZeroI32::get),
            amount.get(),
            overflow,
            change.saturating_abs().get(),
            change.wrapping_abs().get(),
            change.unsigned_abs().get(),
        )
    }

    /// Classify a reversible change and preserve its raw bit pattern for export.
    pub fn direction(delta: i32) -> (bool, bool, u32, i32) {
        let change = NonZeroI32::new(delta).unwrap();
        (
            change.is_positive(),
            change.is_negative(),
            change.cast_unsigned().get(),
            change.abs().get(),
        )
    }

    /// Compare reversal policies before deciding whether to accept an adjustment.
    pub fn reversal(delta: i32) -> (i32, bool, i32, i32) {
        let change = NonZeroI32::new(delta).unwrap();
        let (reversed, overflow) = change.overflowing_neg();
        (
            reversed.get(),
            overflow,
            change.saturating_neg().get(),
            change.wrapping_neg().get(),
        )
    }

    /// Price one line of a compact order with an optional one-unit rush fee.
    pub fn order(price: u32, lots: u32, rush: u32) -> Option<u32> {
        let cents = u16::try_from(price).ok()?;
        let quantity: Result<u8, _> = lots.try_into();
        let units: u32 = quantity.ok()?.into();
        let priority = bool::try_from(rush).ok()?;
        Some(u32::from(cents) * units + u32::from(priority))
    }
}
