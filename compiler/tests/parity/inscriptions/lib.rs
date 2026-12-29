#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Inscriptions;

#[contractimpl]
impl Inscriptions {
    pub fn validate(word: u32) -> (bool, u32, u32, bool) {
        let data = word.to_be_bytes();
        match str::from_utf8(&data) {
            Ok(s) => (true, s.len() as u32, 0, s.is_ascii()),
            Err(e) => (
                false,
                e.valid_up_to() as u32,
                e.error_len().unwrap_or(0) as u32,
                false,
            ),
        }
    }
    pub fn bounds(word: u32, n: u32) -> (u32, u32, bool, bool) {
        let data = word.to_be_bytes();
        let s = str::from_utf8(&data).unwrap_or("");
        let i = n as usize;
        (
            s.floor_char_boundary(i) as u32,
            s.ceil_char_boundary(i) as u32,
            s.is_char_boundary(i),
            s.get(..i).is_some(),
        )
    }
    pub fn prefix(word: u32, n: u32) -> (u32, bool, bool) {
        let data = word.to_be_bytes();
        let s = str::from_utf8(&data).unwrap_or("");
        let Some((a, b)) = s.split_at_checked(n as usize) else {
            return (257, false, false);
        };
        let (l, r) = s.split_at(a.len());
        (
            r.as_bytes()
                .first()
                .copied()
                .map(|v| v as u32)
                .unwrap_or(256),
            l.eq_ignore_ascii_case("id"),
            b.is_empty(),
        )
    }
    pub fn edit(word: u32, n: u32) -> u32 {
        let mut data = word.to_be_bytes();
        let s = str::from_utf8_mut(&mut data).unwrap();
        let (left, right) = s.split_at_mut(n as usize);
        left.make_ascii_uppercase();
        right.make_ascii_lowercase();
        u32::from_be_bytes(data)
    }
    pub fn overwrite(word: u32, n: u32) -> u32 {
        let mut data = word.to_be_bytes();
        let s = str::from_utf8_mut(&mut data).unwrap();
        let (part, rest) = s.split_at_mut_checked(n as usize).unwrap();
        if let Some(v) = part.get_mut(..2) {
            v.make_ascii_lowercase();
        }
        rest.make_ascii_uppercase();
        u32::from_be_bytes(data)
    }
    pub fn margin(word: u32) -> (u32, u32, u32) {
        let data = word.to_be_bytes();
        let s = str::from_utf8(&data).unwrap_or("");
        (
            s.trim_ascii().len() as u32,
            s.trim_ascii_start().len() as u32,
            s.trim_ascii_end().len() as u32,
        )
    }
    pub fn positions(word: u32, n: u32) -> (u32, u32) {
        let data = word.to_be_bytes();
        let s = str::from_utf8(&data).unwrap_or("");
        let i = n as usize;
        let scalar = s.chars().nth(i).unwrap_or('?') as u32;
        let back = s
            .char_indices()
            .rev()
            .nth(i)
            .map(|entry| entry.0 as u32)
            .unwrap_or(4);
        (scalar, back)
    }
    pub fn units(word: u32, n: u32) -> (u32, u32) {
        let data = word.to_be_bytes();
        let s = str::from_utf8(&data).unwrap_or("");
        let i = n as usize;
        let byte = s.bytes().rev().nth(i).map(|b| b as u32).unwrap_or(256);
        let unit = s.encode_utf16().nth(i).map(|u| u as u32).unwrap_or(65536);
        (byte, unit)
    }
    pub fn quoted(word: u32, n: u32, style: u32) -> u32 {
        let data = word.to_be_bytes();
        let s = str::from_utf8(&data).unwrap_or("");
        let i = n as usize;
        let ch = match style {
            0 => s.escape_debug().nth(i),
            1 => s.escape_default().nth(i),
            _ => s.escape_unicode().nth(i),
        };
        ch.unwrap_or('?') as u32
    }
}
