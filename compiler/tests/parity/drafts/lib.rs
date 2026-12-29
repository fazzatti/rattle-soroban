#![no_std]
extern crate alloc;

use alloc::{string::String as Draft, vec::Vec};
use soroban_sdk::{
    auth::ContractContext, contract, contractimpl, Bytes, Env, FromVal, Map, Val, Vec as Values,
};

#[contract]
pub struct Drafts;

#[contractimpl]
impl Drafts {
    /// Edit a UTF-8 heading at byte boundaries and return its original marker.
    pub fn heading(star: bool) -> (u32, u32) {
        let mut s = Draft::new();
        s.push('é');
        s.push_str(":x");
        s.insert(2, if star { '🌟' } else { 'ß' });
        s.insert_str(0, "go");
        (s.len() as u32, s.as_bytes()[4] as u32)
    }

    /// Separate the marker from a stored heading and reuse its empty buffer.
    pub fn marker(star: bool) -> (u32, u32, u32, bool) {
        let mut s = Draft::from(if star { "goé🌟:x" } else { "goé🌙:y" });
        let first = s.remove(0);
        let last = s.pop().unwrap();
        let tag = s.split_off(3);
        s.clear();
        (first as u32, last as u32, tag.len() as u32, s.is_empty())
    }

    /// Replace a multibyte prefix, copy a valid span, then drain the prefix.
    pub fn revision(short: bool) -> (u32, u32, u32) {
        let mut s = Draft::from("x-y");
        s.replace_range(..1, "α");
        s.extend_from_within(..2);
        s.truncate(if short { 4 } else { 6 });
        let prefix = s.drain(..2).collect::<Draft>();
        (prefix.len() as u32, s.len() as u32, s.as_bytes()[0] as u32)
    }

    /// Remove separators from a compact label.
    pub fn compact(code: u32) -> (u32, u32) {
        let mut s = Draft::from("a-");
        s.push(char::from((code & 127) as u8));
        s.retain(|c| c != '-');
        (s.len() as u32, s.as_bytes()[s.len() - 1] as u32)
    }

    /// Preserve a failure offset and the undecodable bytes for repair.
    pub fn packet(code: u32) -> (bool, u32, u32) {
        let pair = [(code >> 8) as u8, code as u8];
        match Draft::from_utf8(Vec::from(pair)) {
            Ok(s) => (true, s.as_str().len() as u32, s.into_bytes()[0] as u32),
            Err(e) => {
                let offset = e.utf8_error().valid_up_to();
                let repaired = Draft::from_utf8_lossy(&pair);
                (false, offset as u32, repaired.len() as u32)
            }
        }
    }

    /// Return the width of a valid UTF-16 label and zero on malformed input.
    pub fn wide(code: u32) -> u32 {
        let units = [(code >> 16) as u16, code as u16];
        match Draft::from_utf16(&units) {
            Ok(s) => s.len() as u32,
            Err(_) => 0,
        }
    }

    /// Repair a UTF-16 label, replacing only unpaired surrogates.
    pub fn repair(code: u32) -> (u32, u32) {
        let units = [(code >> 16) as u16, code as u16];
        let repaired = Draft::from_utf16_lossy(&units);
        (repaired.len() as u32, repaired.as_bytes()[0] as u32)
    }

    /// Borrow, freeze and release a short label before copying it into SDK Bytes.
    pub fn seal(e: Env, loud: bool) -> Bytes {
        let mut s = Draft::from("go");
        let label = s.as_mut_str();
        if loud {
            label.make_ascii_uppercase();
        }
        let fixed = s.into_boxed_str();
        let owned = fixed.into_string();
        let released = owned.leak();
        Bytes::from_slice(&e, released.as_bytes())
    }

    /// Compare logical byte length to reserved storage without exposing addresses.
    pub fn room(extra: u32) -> (u32, u32, u32, u32, u32, bool) {
        let mut s = Draft::with_capacity(3);
        s.push_str("note");
        let initial = s.capacity();
        s.reserve(12);
        let expanded = s.capacity();
        s.shrink_to(6);
        let small = s.capacity();
        s.reserve_exact(20);
        let exact = s.capacity();
        let ok = s.try_reserve(usize::MAX).is_err();
        s.try_reserve_exact((extra % 8 + 21) as usize).unwrap();
        let final_size = s.capacity();
        s.shrink_to_fit();
        (
            initial as u32,
            expanded as u32,
            small as u32,
            exact as u32,
            final_size as u32,
            ok && s.capacity() == s.len(),
        )
    }

    /// Transfer storage and compare identities without dereferencing a raw pointer.
    pub fn parts(n: u32) -> (bool, u32, u32) {
        let mut s = Draft::with_capacity((n % 8 + 3) as usize);
        s.push_str("id:");
        let start = s.as_ptr();
        let writable = s.as_mut_ptr();
        let (ptr, len, cap) = s.into_raw_parts();
        (
            start == ptr.cast_const() && writable == ptr,
            len as u32,
            cap as u32,
        )
    }

    /// Return a receipt label. Formatting a repeated operand evaluates it once.
    pub fn receipt(e: Env, order: u32, paid: bool, batch: Bytes) -> (Bytes, u32) {
        let mut calls = 0u32;
        let s = alloc::format!(
            "{{{order}}} paid={} batch={data:?}/{data:?}",
            paid,
            data = {
                calls += 1;
                batch
            }
        );
        (Bytes::from_slice(&e, s.as_bytes()), calls)
    }

    /// Render signed and unsigned settlement counters in guest memory.
    pub fn display(e: Env, x: u64, y: i64, z: u128, t: i128) -> Bytes {
        let text = alloc::format!("{x}|{y:?}|{z}|{t:?}");
        Bytes::from_slice(&e, text.as_bytes())
    }

    pub fn wide_vec(e: Env, xs: Values<u64>) -> Bytes {
        let text = alloc::format!("{xs:?}");
        Bytes::from_slice(&e, text.as_bytes())
    }

    pub fn wide_map(e: Env, xs: Map<u64, i64>) -> Bytes {
        let text = alloc::format!("{xs:?}");
        Bytes::from_slice(&e, text.as_bytes())
    }

    pub fn arguments(e: Env, xs: Values<Val>) -> Bytes {
        let text = alloc::format!("{xs:?}");
        Bytes::from_slice(&e, text.as_bytes())
    }

    /// A repeated vector field is read once per occurrence, in display order.
    pub fn batches(e: Env, first: Values<Val>, second: Values<Val>, n: u32) -> Bytes {
        let text = alloc::format!("#{n} {second:?} + {first:?} + {second:?}");
        Bytes::from_slice(&e, text.as_bytes())
    }

    pub fn preview(e: Env, raw: Val) -> Bytes {
        let context: ContractContext = FromVal::from_val(&e, &raw);
        let text = alloc::format!("Confirm {context:?}");
        Bytes::from_slice(&e, text.as_bytes())
    }

    /// Render an authorization and a separate list in display order.
    pub fn combined(e: Env, raw: Val, xs: Values<Val>) -> Bytes {
        let context: ContractContext = FromVal::from_val(&e, &raw);
        let text = alloc::format!("A={context:?} X={xs:?} B={context:?}");
        Bytes::from_slice(&e, text.as_bytes())
    }
}
