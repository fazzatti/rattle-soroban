#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Alphabet;

#[contractimpl]
impl Alphabet {
    pub fn properties(n: u32) -> u32 {
        let c = char::from_u32(n).unwrap_or(char::REPLACEMENT_CHARACTER);
        (c.is_alphabetic() as u32)
            | ((c.is_numeric() as u32) << 1)
            | ((c.is_uppercase() as u32) << 2)
            | ((c.is_lowercase() as u32) << 3)
            | ((c.is_whitespace() as u32) << 4)
            | ((c.is_control() as u32) << 5)
            | ((c.is_alphanumeric() as u32) << 6)
    }
    pub fn ascii(n: u32) -> (u32, u32, u32, bool) {
        let mut c = char::from_u32(n).unwrap_or('\u{fffd}');
        let flags = (c.is_ascii() as u32)
            | ((c.is_ascii_alphabetic() as u32) << 1)
            | ((c.is_ascii_alphanumeric() as u32) << 2)
            | ((c.is_ascii_control() as u32) << 3)
            | ((c.is_ascii_digit() as u32) << 4)
            | ((c.is_ascii_graphic() as u32) << 5)
            | ((c.is_ascii_hexdigit() as u32) << 6)
            | ((c.is_ascii_lowercase() as u32) << 7)
            | ((c.is_ascii_punctuation() as u32) << 8)
            | ((c.is_ascii_uppercase() as u32) << 9)
            | ((c.is_ascii_whitespace() as u32) << 10);
        let lower = c.to_ascii_lowercase();
        let upper = c.to_ascii_uppercase();
        c.make_ascii_uppercase();
        let ok = c == upper && c.eq_ignore_ascii_case(&lower);
        c.make_ascii_lowercase();
        (flags, upper as u32, lower as u32, ok && c == lower)
    }
    pub fn digits(n: u32, base: u32) -> (u32, bool, u32) {
        let c = char::from_u32(n).unwrap_or('?');
        let digit = c.to_digit(base);
        let code = char::from_digit(digit.unwrap_or(36), base).unwrap_or('?');
        (digit.unwrap_or(36), c.is_digit(base), code as u32)
    }
    pub fn cases(n: u32, i: u32) -> (u32, u32) {
        let c = char::from_u32(n).unwrap_or('\u{fffd}');
        let upper = c.to_uppercase().nth(i as usize).unwrap_or('?');
        let lower = c.to_lowercase().nth(i as usize).unwrap_or('?');
        (upper as u32, lower as u32)
    }
    pub fn notation(n: u32, i: u32) -> (u32, u32, u32) {
        let c = char::from_u32(n).unwrap_or('\u{fffd}');
        let plain = c.escape_default().nth(i as usize).unwrap_or('?');
        let debug = c.escape_debug().nth(i as usize).unwrap_or('?');
        let unicode = c.escape_unicode().nth(i as usize).unwrap_or('?');
        (plain as u32, debug as u32, unicode as u32)
    }
    pub fn units(n: u32) -> (u32, u32, u32, u32) {
        let c = char::from_u32(n).unwrap();
        let mut data = [42u8; 4];
        let mut words = [0u16; 2];
        c.encode_utf8(&mut data);
        c.encode_utf16(&mut words);
        let packed = (words[0] as u32) << 16 | words[1] as u32;
        (
            u32::from_be_bytes(data),
            packed,
            c.len_utf8() as u32,
            c.len_utf16() as u32,
        )
    }
    pub fn stream(a: u32, b: u32, x: u32) -> (u32, u32, u32) {
        let data = [a as u16, b as u16, x as u16];
        let mut chars = char::decode_utf16(data);
        let first = chars
            .next()
            .unwrap()
            .unwrap_or_else(|e| char::from_u32(0x10000 + e.unpaired_surrogate() as u32).unwrap());
        let second = chars.next().unwrap().unwrap_or('\u{fffd}');
        let last = chars
            .next()
            .map(|v| v.unwrap_or('\u{fffd}') as u32)
            .unwrap_or(0x110000);
        (first as u32, second as u32, last)
    }
}
