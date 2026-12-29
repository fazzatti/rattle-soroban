#![no_std]
use soroban_sdk::{contract, contractimpl};
#[contract]
pub struct Codec;
#[contractimpl]
impl Codec {
    pub fn escaped(a: u32, b: u32, i: u32) -> (u32, u32, u32) {
        let row = [a as u8, b as u8];
        let width = row.escape_ascii().count() as u32;
        let at = row
            .escape_ascii()
            .nth(i as usize)
            .map(|v| v as u32)
            .unwrap_or(256);
        let back = row
            .escape_ascii()
            .rev()
            .nth(i as usize)
            .map(|v| v as u32)
            .unwrap_or(256);
        (width, at, back)
    }

    pub fn chunk(word: u32, n: u32) -> (u32, u32, u32) {
        let bytes = word.to_be_bytes();
        let input = &bytes[..n as usize];
        let Some(first) = input.utf8_chunks().next() else {
            return (0, 0, 0);
        };
        (
            first.valid().len() as u32,
            first.invalid().len() as u32,
            first.invalid().first().copied().unwrap_or(0) as u32,
        )
    }

    pub fn segments(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        bytes.utf8_chunks().fold(0u32, |v, piece| {
            let good = piece.valid().len() as u32;
            let bad = piece.invalid().len() as u32;
            v * 32 + good * 4 + bad
        })
    }
}
