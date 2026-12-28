#![no_std]
use soroban_sdk::iter::{UnwrappedEnumerable, UnwrappedIter};
use soroban_sdk::{contract, contractimpl, Bytes, ConversionError, Map, Vec};

#[contract]
pub struct Streams;

#[contractimpl]
impl Streams {
    pub fn total(xs: Vec<u32>, floor: u32) -> u32 {
        assert!(xs.len() <= 4);
        xs.iter()
            .filter(|&x| x >= floor)
            .map(|x| x - floor)
            .sum::<u32>()
    }

    pub fn weighted(xs: Vec<u32>) -> u32 {
        assert!(xs.len() <= 4);
        let mut total = 0u32;
        for (i, x) in xs.iter().enumerate() {
            total = total.wrapping_add((i as u32 + 1).wrapping_mul(x));
        }
        total
    }

    pub fn first_full(xs: Vec<u32>, limit: u32) -> Option<u32> {
        assert!(xs.len() <= 4);
        xs.iter().find(|x| *x >= limit)
    }

    pub fn last_safe(xs: Vec<u32>) -> Option<u32> {
        assert!(xs.len() <= 4);
        xs.into_iter().rev().find_map(|v| v.checked_mul(2))
    }

    pub fn checks(xs: Vec<u32>, n: u32) -> (bool, bool, Option<u32>) {
        assert!(xs.len() <= 4);
        let any = xs.iter().any(|v| v == n);
        let all = xs.iter().all(|v| v <= n);
        let pos = xs.iter().position(|v| v == n);
        (any, all, pos.map(|i| i as u32))
    }

    pub fn bounds(xs: Vec<u32>) -> (Option<u32>, Option<u32>, Option<u32>) {
        assert!(xs.len() <= 4);
        let min = xs.iter().min();
        let max = xs.iter().max();
        let total = xs.iter().reduce(|a, b| a.saturating_add(b));
        (min, max, total)
    }

    pub fn page(xs: Vec<u32>, start: u32, limit: u32) -> u64 {
        assert!(xs.len() <= 4);
        xs.iter()
            .skip(start as usize)
            .take(limit as usize)
            .fold(0u64, |sum, x| sum + u64::from(x))
    }

    pub fn bytes(raw: Bytes) -> u32 {
        assert!(raw.len() <= 4);
        raw.iter().step_by(2).map(|v| v as u32).sum()
    }

    pub fn entries(xs: Map<u32, u32>) -> u32 {
        assert!(xs.len() <= 4);
        let mut out = 0u32;
        for (k, v) in xs {
            out = out.wrapping_add(k ^ v);
        }
        out
    }

    pub fn count(xs: Vec<u32>) -> u32 {
        assert!(xs.len() <= 4);
        let n = xs.try_iter().filter_map(|v| v.ok()).count();
        n as u32
    }

    pub fn head(xs: Vec<u32>) -> u32 {
        xs.iter().take(2).fold(0u32, |n, v| n.saturating_add(v))
    }

    pub fn roll(xs: Vec<u32>) -> u32 {
        assert!(xs.len() <= 4);
        xs.iter().rfold(0u32, |n, v| n.rotate_left(1) ^ v)
    }

    pub fn range(n: u32) -> u32 {
        let mut seen = 0u32;
        for _ in n..=n.saturating_add(2) {
            seen += 1;
        }
        seen
    }

    pub fn edges(xs: Vec<u32>) -> (Option<u32>, Option<u32>, u32) {
        let mut it: UnwrappedIter<_, u32, ConversionError> =
            <_ as UnwrappedEnumerable<_, u32, _>>::unwrapped(xs.try_iter());
        let first = it.next();
        let last = it.next_back();
        (first, last, it.len() as u32)
    }

    pub fn prefix(xs: Vec<u32>) -> u64 {
        UnwrappedEnumerable::unwrapped(xs.into_try_iter())
            .take(2)
            .fold(0u64, |sum, n| sum + u64::from(n))
    }
}
