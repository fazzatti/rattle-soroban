#![no_std]
use core::cmp::Ordering::{Equal, Greater, Less};
use soroban_sdk::{contract, contractimpl, Env, Vec};

#[contract]
pub struct Ranking;

#[contractimpl]
impl Ranking {
    pub fn compare(a: i32, b: i32, favor: bool) -> (bool, bool, bool, bool, bool, bool, i32, u32) {
        let order = a.cmp(&b);
        let mut ties = 0u32;
        let final_order = order
            .then_with(|| {
                ties += 1;
                favor.cmp(&false)
            })
            .then(a.partial_cmp(&b).unwrap().reverse());
        let sign = match final_order {
            Less => -1,
            Equal => 0,
            Greater => 1,
        };
        (
            order.is_eq(),
            order.is_ne(),
            order.is_lt(),
            order.is_gt(),
            order.is_le(),
            order.is_ge(),
            sign,
            ties,
        )
    }

    pub fn sort(e: Env, a: u32, b: u32, c: u32, d: u32, f: u32) -> Vec<u32> {
        let mut row = [a, b, c, d, f];
        row.sort_unstable();
        Vec::from_array(&e, row)
    }

    pub fn descending(e: Env, a: i32, b: i32, c: i32, d: i32, n: u32) -> (Vec<i32>, u32) {
        let mut row = [a, b, c, d];
        let mut calls = 0u32;
        row[..n as usize].sort_unstable_by(|x, y| {
            calls += 1;
            y.cmp(x)
        });
        (Vec::from_array(&e, row), calls)
    }

    pub fn tickets(e: Env, a: u32, b: u32, c: u32, d: u32) -> (Vec<u32>, u32) {
        let mut row = [a, b, c, d];
        let mut calls = 0u32;
        row.sort_unstable_by_key(|x| {
            calls += 1;
            *x % 10
        });
        (Vec::from_array(&e, row), calls)
    }

    pub fn ordered(a: i32, b: i32, c: i32, d: i32, n: u32) -> (bool, bool, bool, u32) {
        let row = [a, b, c, d];
        let data = &row[..n as usize];
        let mut keys = 0u32;
        (
            data.is_sorted(),
            data.is_sorted_by(|x, y| x >= y),
            data.is_sorted_by_key(|v| {
                keys += 1;
                v.unsigned_abs()
            }),
            keys,
        )
    }

    pub fn locate(k: u32, n: u32) -> (bool, u32, u32, u32) {
        let row = [1u32, 3, 3, 3, 6, 9];
        let data = &row[..n as usize];
        let (found, index) = match data.binary_search(&k) {
            Ok(i) => (true, i as u32),
            Err(i) => (false, i as u32),
        };
        (
            found,
            index,
            data.partition_point(|v| *v < k) as u32,
            data.partition_point(|v| *v <= k) as u32,
        )
    }

    pub fn trace(k: u32, n: u32) -> (Option<u32>, Option<u32>, u32) {
        let row = [10u32, 30, 31, 32, 60, 90];
        let data = &row[..n as usize];
        let mut trace = 0u32;
        let attempt = data.binary_search_by(|v| {
            trace = trace * 100 + *v;
            (*v / 10).cmp(&k)
        });
        let other = data.binary_search_by_key(&k, |v| *v / 10);
        (
            attempt.ok().map(|i| i as u32),
            other.err().map(|i| i as u32),
            trace,
        )
    }

    pub fn edit(e: Env, a: u32, b: u32, c: u32, n: u32) -> (Vec<u32>, u32, u32) {
        let mut row = [a, b, c];
        let mut other = [0u32, 1, 2, 3];
        let mut visits = 0u32;
        row[{
            visits += 1;
            0
        }..n as usize]
            .swap_with_slice(&mut other[1..1 + n as usize]);
        row.get_mut(..n as usize).unwrap().reverse();
        let previous = core::mem::replace(&mut row[0], other[1]);
        let mut pair = (row[0], row[1]);
        core::mem::swap(&mut pair.0, &mut pair.1);
        row[0] = pair.0;
        row[1] = pair.1;
        (Vec::from_array(&e, row), previous, visits)
    }
}
