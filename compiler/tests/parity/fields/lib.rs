#![no_std]
use soroban_sdk::{contract, contractimpl};

/// Read the byte width of a delimited field. Five signals a missing field.
#[contract]
pub struct Fields;

#[contractimpl]
impl Fields {
    pub fn components(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.split('/')
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn pair(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.splitn(2, '/')
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn chunks(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.split_terminator('/')
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn separators(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.split_inclusive('/')
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn markers(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.matches("..")
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn positions(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.match_indices("..")
            .nth(i)
            .map(|(idx, _)| idx as u32)
            .unwrap_or(5)
    }

    pub fn records(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.lines().nth(i).map(|part| part.len() as u32).unwrap_or(5)
    }

    pub fn words(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.split_whitespace()
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn ascii(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.split_ascii_whitespace()
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn back_components(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.rsplit('/')
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn back_pair(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.rsplitn(2, '/')
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn back_chunks(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.rsplit_terminator('/')
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn back_markers(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.rmatches("..")
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }

    pub fn back_positions(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.rmatch_indices("..")
            .nth(i)
            .map(|(idx, _)| idx as u32)
            .unwrap_or(5)
    }

    pub fn legacy(word: u32, index: u32) -> u32 {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        let i = index as usize;
        s.lines_any()
            .nth(i)
            .map(|part| part.len() as u32)
            .unwrap_or(5)
    }
}
