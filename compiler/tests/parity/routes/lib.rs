#![no_std]
use soroban_sdk::{contract, contractimpl};

/// Classify compact path headers. Five signals a missing boundary.
#[contract]
pub struct Routes;

#[contractimpl]
impl Routes {
    pub fn locate(word: u32) -> (bool, u32, u32) {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        (
            s.contains(".."),
            s.find('/').unwrap_or(5) as u32,
            s.rfind('/').unwrap_or(5) as u32,
        )
    }

    pub fn rooted(word: u32) -> (bool, bool) {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        (s.starts_with('/'), s.ends_with('/'))
    }

    pub fn strip(word: u32) -> (u32, u32) {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        (
            s.strip_prefix("id").map(|t| t.len() as u32).unwrap_or(5),
            s.strip_suffix(".x").map(|t| t.len() as u32).unwrap_or(5),
        )
    }

    pub fn parent(word: u32) -> (u32, u32) {
        let bytes = word.to_be_bytes();
        let s = str::from_utf8(&bytes).unwrap_or("");
        (
            s.split_once('/')
                .map(|(first, _)| first.len() as u32)
                .unwrap_or(5),
            s.rsplit_once('/')
                .map(|(_, last)| last.len() as u32)
                .unwrap_or(5),
        )
    }
}
