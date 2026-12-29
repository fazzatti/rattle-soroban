#![no_std]
extern crate alloc;
use alloc::vec::Vec;
use soroban_sdk::{contract, contractimpl, Bytes, Env};

#[contract]
pub struct Reservations;

#[contractimpl]
impl Reservations {
    pub fn quota(items: u32, extra: u32) -> (u32, u32, u32, u32) {
        let initial = (items % 8) as usize;
        let additional = (extra % 9) as usize;
        let mut batch = Vec::with_capacity(initial);
        batch.push(items);
        batch.reserve(additional);
        let room = batch.capacity();
        batch.reserve_exact(additional + 8);
        let reserved = batch.capacity();
        batch.shrink_to(initial);
        let kept = batch.capacity();
        batch.shrink_to_fit();
        (
            room as u32,
            reserved as u32,
            kept as u32,
            batch.capacity() as u32,
        )
    }

    pub fn budget(fee: u32, pages: u32) -> (bool, u32, bool, u32) {
        // The sentinel overflows layout arithmetic before any allocation.
        let additional = if pages == u32::MAX {
            usize::MAX
        } else {
            (pages % 9) as usize
        };
        let mut charges = Vec::from([fee, fee.wrapping_add(1)]);
        let accepted = charges.try_reserve(additional).is_ok();
        let before = charges.capacity();
        let extended = charges
            .try_reserve_exact(additional.saturating_add(8))
            .is_ok();
        (accepted, before as u32, extended, charges.capacity() as u32)
    }

    pub fn stage(items: u32, quote: u32) -> (u32, u32, u32) {
        let mut values = Vec::with_capacity((items % 8 + 2) as usize);
        values.push(items);
        let spare = values.spare_capacity_mut();
        let free = spare.len();
        let preview = spare[0].write(quote);
        *preview = preview.wrapping_add(1);
        let outcome = *preview;
        (outcome, free as u32, values.len() as u32)
    }

    pub fn seal(a: u32, b: u32) -> (bool, u32, u32, u32) {
        let mut cells = Vec::with_capacity((a % 8 + 2) as usize);
        cells.push(a);
        cells.push(b);
        let start = cells.as_mut_ptr();
        let check = cells.as_ptr();
        let end = cells.as_ptr_range().end;
        let checksum = cells[0].wrapping_add(cells[1]);
        let (data, n, cap) = cells.into_raw_parts();
        let contiguous =
            start == data && check == data.cast_const() && end == data.wrapping_add(n).cast_const();
        (contiguous, n as u32, cap as u32, checksum)
    }

    pub fn text_span(code: u32) -> (bool, u32, u32) {
        let mut buffer = [0u8; 6];
        let origin = buffer.as_ptr();
        let scalar = if code & 1 == 0 { 'é' } else { '🌊' };
        let label = scalar.encode_utf8(&mut buffer[1..]);
        let shared = label.as_ptr();
        let mutable = label.as_mut_ptr();
        let end = label.as_bytes().as_ptr_range().end;
        let width = label.len();
        let valid = shared == origin.wrapping_add(1)
            && mutable.cast_const() == shared
            && end == shared.wrapping_add(width);
        (valid, width as u32, buffer[1] as u32)
    }

    pub fn packet(e: Env, first: u32, second: u32) -> Bytes {
        let mut payload = Vec::with_capacity(5);
        payload.extend_from_slice(&[first as u8, second as u8]);
        let mut frame = payload.into_boxed_slice();
        frame.swap(0, 1);
        let buffer = frame.into_vec();
        let labels = buffer.leak();
        labels[0] = labels[0].wrapping_add(1);
        Bytes::from_slice(&e, labels)
    }
}
