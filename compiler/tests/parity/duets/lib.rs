#![no_std]
use soroban_sdk::{contract, contractimpl, Vec};

#[contract]
pub struct Duets;

#[contractimpl]
impl Duets {
    pub fn subtotal(prices: Vec<u32>, quantities: Vec<u32>) -> u64 {
        assert!(prices.len() <= 4 && quantities.len() <= 4);
        prices
            .iter()
            .zip(quantities.iter())
            .fold(0u64, |sum, (p, q)| sum + u64::from(p) * u64::from(q))
    }

    pub fn select(a: Vec<u32>, b: Vec<u32>) -> (u32, u32, u32) {
        assert!(a.len() <= 4 && b.len() <= 4);
        let mut left = 0u32;
        let mut right = 0u32;
        let mut score = 0u32;
        for (x, y) in a
            .iter()
            .inspect(|_| left += 1)
            .filter(|&x| x > 0)
            .zip(b.iter().inspect(|_| right += 1).filter(|&y| y > 1))
        {
            score = score.wrapping_add(x.wrapping_mul(y));
            if x == y {
                break;
            }
        }
        (score, left, right)
    }

    pub fn history(first: Vec<i32>, second: Vec<i32>) -> (i32, i32) {
        assert!(first.len() <= 3 && second.len() <= 3);
        let a = first
            .iter()
            .chain(second.iter())
            .fold(0i32, |s, v| s.wrapping_mul(7).wrapping_add(v));
        let b = first
            .iter()
            .chain(second.iter())
            .rev()
            .fold(0i32, |s, v| s.wrapping_mul(7).wrapping_add(v));
        (a, b)
    }

    pub fn last(x: u32, y: u32, z: u32) -> u32 {
        let all = [x, y, z];
        all.iter()
            .zip([1u32, 2, 3].iter())
            .fold(0u32, |s, (x, &factor)| {
                s.wrapping_add(x.wrapping_mul(factor))
            })
    }

    pub fn cutoff(n: u32) -> (u32, u32) {
        let mut calls = 0u32;
        let mut total = 0u32;
        for (x, y) in (1u32..=5)
            .inspect(|_| calls += 1)
            .zip((u32::MAX - 1)..=u32::MAX)
        {
            total = total.wrapping_add(y.wrapping_mul(x));
            if n == x {
                break;
            }
        }
        (calls, total)
    }
}
