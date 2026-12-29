#![no_std]
extern crate alloc;
use alloc::vec::Vec as Buffer;
use soroban_sdk::{contract, contractimpl, Address};

#[contract]
pub struct Trails;

#[contractimpl]
impl Trails {
    pub fn awards(a: u32, b: u32, c: u32) -> (u32, u32, u32, u32, u32) {
        let scores = [a, b, c];
        let mut visits = 0u32;
        let first = scores
            .into_iter()
            .min_by_key(|x| {
                visits += 1;
                *x % 3
            })
            .unwrap();
        let last = scores.into_iter().max_by_key(|v| *v % 3).unwrap();
        let lo = scores
            .into_iter()
            .min_by(|x, y| (*x % 2).cmp(&(*y % 2)))
            .unwrap();
        let hi = scores
            .into_iter()
            .max_by(|x, y| (*x % 2).cmp(&(*y % 2)))
            .unwrap();
        (first, last, lo, hi, visits)
    }

    pub fn order(a: u32, b: u32, c: u32) -> (bool, bool, bool, u32) {
        let scores = [a, b, c];
        let mut calls = 0u32;
        let plain = scores.into_iter().is_sorted();
        let strict = scores.iter().is_sorted_by(|x, y| **x > **y);
        let keys = scores.into_iter().is_sorted_by_key(|x| {
            calls += 1;
            x % 3
        });
        (plain, strict, keys, calls)
    }

    pub fn back(a: u32, b: u32, c: u32, n: u32) -> (Option<u32>, Option<u32>, Option<u32>, u32) {
        let row = [a, b, c];
        let pos = row.iter().rposition(|&x| x >= n).map(|i| i as u32);
        let found = row.into_iter().rfind(|&x| x < n);
        let target = row.into_iter().nth_back(n as usize);
        let fwd = row.into_iter().nth(n as usize);
        let end = row.into_iter().map(|x| x ^ n).next_back().unwrap();
        (pos, found, target, fwd.unwrap_or(0) ^ end)
    }

    pub fn cutoff(a: u32, b: u32, c: u32, cap: u32) -> (u32, u32, u32) {
        let row = [a, b, c];
        let mut visits = 0u32;
        let last = row
            .into_iter()
            .inspect(|_| {
                visits += 1;
            })
            .scan(0u32, |s, x| {
                *s = s.saturating_add(x);
                (*s <= cap).then_some(*s)
            })
            .last()
            .unwrap_or(0);
        let max = row
            .into_iter()
            .skip_while(|&v| v == 0)
            .take_while(|&v| v <= cap)
            .map_while(|v| v.checked_add(1))
            .max()
            .unwrap_or(0);
        (last, visits, max)
    }

    pub fn queue(a: u32, b: u32, c: u32) -> (u32, u32, u32, u32, u32) {
        let row = [a, b, c];
        let mut visits = 0u32;
        let mut it = row
            .iter()
            .copied()
            .inspect(|_| {
                visits += 1;
            })
            .peekable();
        let first = it.peek().copied().unwrap();
        let same = it.peek().copied().unwrap();
        let one = it.next().unwrap();
        let two = it.by_ref().take(1).sum::<u32>();
        let end = it.fuse().sum::<u32>();
        assert!(one == first);
        (first, same, two, end, visits)
    }

    pub fn owners(a: Address, b: Address, n: u32) -> Option<Address> {
        let row = [a, b];
        row.iter().cloned().cycle().take(4).nth(n as usize)
    }

    pub fn counts(a: i32, b: i32, step: u32) -> (u32, u32, u32) {
        let (min, max) = (a..b).skip(1).step_by(step as usize).size_hint();
        let len = (a..b).len();
        (min as u32, max.unwrap() as u32, len as u32)
    }

    pub fn channels(a: u32, b: u32, c: u32) -> (u32, u32, u32, u32) {
        let (even, odd) = [a, b, c]
            .into_iter()
            .partition::<Buffer<_>, _>(|x| *x % 2 == 0);
        let (left, right) = [(a, b), (b, c)]
            .into_iter()
            .unzip::<_, _, Buffer<_>, Buffer<_>>();
        (even.len() as u32, odd.len() as u32, left[1], right[1])
    }

    pub fn expand(a: u32, b: u32) -> (u32, u32) {
        let row = [a, b];
        let first = row
            .into_iter()
            .flat_map(|x| [x, x ^ 1])
            .take(3)
            .fold(0u32, |s, x| s ^ x);
        let last = [a.checked_add(1), b.checked_add(1)]
            .into_iter()
            .flatten()
            .fold(0u32, |s, x| s.wrapping_add(x));
        (first, last)
    }

    pub fn relation(a: u32, b: u32, c: u32) -> (bool, bool, bool, bool) {
        let row = [a, b];
        let other = [a, c];
        let lo = row.into_iter().lt(other);
        let hi = row.into_iter().gt(other);
        let le = row.into_iter().le(other);
        let ge = row.into_iter().ge(other);
        (lo, hi, le, ge)
    }

    pub fn prefix(a: u32, b: u32, n: u32) -> (bool, bool, bool, bool) {
        let x = [a, b];
        let y = [a, n];
        let eq = x.into_iter().eq(y);
        let ne = x.into_iter().ne(y);
        let less = x.into_iter().take(n as usize).cmp(y).is_lt();
        let more = x
            .into_iter()
            .partial_cmp(y.into_iter().take(n as usize))
            .unwrap()
            .is_gt();
        (eq, ne, less, more)
    }

    pub fn budget(a: u32, b: u32, c: u32, n: u32) -> (Option<u32>, Option<u32>, bool, u32) {
        let row = [a, b, c];
        let sum = row.into_iter().try_fold(0u32, |s, x| s.checked_add(x));
        let left = row.into_iter().try_rfold(n, |s, x| s.checked_sub(x));
        let ok = row.into_iter().try_for_each(|x| (x <= n).then_some(()));
        let prod = row.into_iter().map(|v| v % 7).product::<u32>();
        (sum, left, ok.is_some(), prod)
    }

    pub fn capacity(start: u64, end: u64, extra: u32) -> (u32, Option<u32>, u32, Option<u32>) {
        let (lo, hi) = (start..=end).size_hint();
        let (more, max) = (start..end).chain(0u64..extra as u64).size_hint();
        (
            lo as u32,
            hi.map(|n| n as u32),
            more as u32,
            max.map(|n| n as u32),
        )
    }

    pub fn trim(n: u32, stride: u32) -> (u32, u32, u32, u32) {
        let mut seen = 0u32;
        let a = (1u32..5)
            .inspect(|_| seen += 1)
            .take(n as usize)
            .rev()
            .fold(0u32, |s, x| s * 10 + x);
        let b = (1u32..5)
            .skip(n as usize)
            .rev()
            .fold(0u32, |s, x| s * 10 + x);
        let c = (1u32..5)
            .step_by(stride as usize)
            .rev()
            .fold(0u32, |s, x| s * 10 + x);
        (a, b, c, seen)
    }

    pub fn pairs(a: u32, b: u32, c: u32) -> u32 {
        [a, b, c]
            .iter()
            .zip([7u32, 8].iter())
            .rev()
            .fold(0u32, |s, (x, y)| s.rotate_left(1) ^ *x ^ *y)
    }
}
