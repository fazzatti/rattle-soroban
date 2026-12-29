#![no_std]
use soroban_sdk::{contract, contractimpl};

/// Normalize padded UTF-8 labels before recording their byte length.
#[contract]
pub struct Margins;

#[contractimpl]
impl Margins {
    pub fn padding(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim().len() as u32
    }

    pub fn leading(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_start().len() as u32
    }

    pub fn trailing(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_end().len() as u32
    }

    pub fn both(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_matches('/').len() as u32
    }

    pub fn prefix(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_start_matches("id").len() as u32
    }

    pub fn suffix(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_end_matches(".x").len() as u32
    }

    pub fn left(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_left().len() as u32
    }

    pub fn right(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_right().len() as u32
    }

    pub fn open(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_left_matches('/').len() as u32
    }

    pub fn close(word: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        s.trim_right_matches('/').len() as u32
    }
}
