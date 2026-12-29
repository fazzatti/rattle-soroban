#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Spans;

#[contractimpl]
impl Spans {
    pub fn normalize(valid: bool, whole: bool) -> u32 {
        let mut bytes = [if valid { 65u8 } else { 255u8 }, 66u8];
        let text = core::str::from_utf8_mut(&mut bytes);
        if let Ok(s) = text {
            let end = if whole { 2usize } else { 3usize };
            let span = s.get_mut(..end);
            if let Some(part) = span {
                part.make_ascii_lowercase();
            }
        }
        bytes[1] as u32
    }

    pub fn partition(enabled: bool) -> u32 {
        let mut row = [5u32, 8];
        let cut = if enabled { 1usize } else { 3usize };
        let halves = row.split_at_mut_checked(cut);
        if let Some((left, right)) = halves {
            left[0] = 3;
            right[0] = 4;
        }
        row[0] * 10 + row[1]
    }

    pub fn exchange(first: u32, second: u32, at: u32) -> (u32, u32, bool) {
        let mut row = [first, second];
        let selected = row.get_disjoint_mut([0, at as usize]);
        let changed = match selected {
            Ok([a, b]) => {
                *a = second;
                *b = first;
                true
            }
            Err(_) => false,
        };
        (row[0], row[1], changed)
    }
}
