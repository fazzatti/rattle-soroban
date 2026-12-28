#![no_std]
use core::num::{IntErrorKind, NonZeroI8};
use core::str::ParseBoolError;
use soroban_sdk::{contract, contractimpl, BytesN};

fn reason(kind: &IntErrorKind) -> u32 {
    match kind {
        IntErrorKind::Empty => 1,
        IntErrorKind::InvalidDigit => 2,
        IntErrorKind::PosOverflow => 3,
        IntErrorKind::NegOverflow => 4,
        IntErrorKind::Zero => 5,
        _ => 8,
    }
}

#[contract]
pub struct Parsing;

#[contractimpl]
impl Parsing {
    /// Read one decimal digit without accepting whitespace or a leading sign.
    pub fn digit(byte: u32) -> Option<u32> {
        let data = [byte as u8];
        let text = str::from_utf8(&data).ok()?;
        text.parse::<u32>().ok()
    }

    /// Read a nonzero signed adjustment from a UTF-8 field, preserving the failure reason.
    pub fn adjustment(word: u32, len: u32) -> (i32, u32) {
        let data = word.to_be_bytes();
        let Ok(text) = str::from_utf8(&data) else {
            return (0, 6);
        };
        let Some(field) = text.get(..len as usize) else {
            return (0, 7);
        };
        match field.parse::<NonZeroI8>() {
            Ok(value) => (value.get() as i32, 0),
            Err(err) => (0, reason(err.kind())),
        }
    }

    /// Decode a signed byte in the caller's radix. Code 9 flags an invalid base.
    pub fn radix(word: u32, len: u32, base: u32) -> (i32, u32) {
        if !(2..=36).contains(&base) {
            return (0, 9);
        }
        let data = word.to_be_bytes();
        let Ok(text) = str::from_utf8(&data) else {
            return (0, 6);
        };
        let Some(field) = text.get(..len as usize) else {
            return (0, 7);
        };
        match i8::from_str_radix(field, base) {
            Ok(value) => (value as i32, 0),
            Err(err) => (0, reason(err.kind())),
        }
    }

    /// Accept only the lowercase switch settings true or false.
    pub fn enabled(field: BytesN<5>, len: u32) -> Option<bool> {
        let data = field.to_array();
        let text = str::from_utf8(&data).ok()?.get(..len as usize)?;
        let parsed: Result<bool, ParseBoolError> = text.parse();
        parsed.ok()
    }

    /// Require one complete scalar for a compact display label.
    pub fn label(word: u32, len: u32) -> Option<u32> {
        let data = word.to_be_bytes();
        let text = str::from_utf8(&data).ok()?.get(..len as usize)?;
        let scalar: char = text.parse().ok()?;
        Some(scalar as u32)
    }
}
