#![no_std]
use soroban_sdk::{contract, contractimpl, Address, Bytes, BytesN, Env, Map, Symbol, Vec};

mod config {
    pub const WIDTH: usize = 4;
    pub const FIRST: &str = "first";
}
use config::WIDTH as N;

fn credit(x: &mut u32, n: u32) -> Option<u32> {
    let value = x.checked_add(n)?;
    *x = value;
    Some(value)
}

fn rebalance(left: &mut u32, right: &mut u32, n: u32) -> bool {
    if *left < n {
        return false;
    }
    if credit(right, n).is_none() {
        return false;
    }
    *left -= n;
    true
}

#[contract]
pub struct Directory;

#[contractimpl]
impl Directory {
    pub fn shift(a: u32, b: u32, n: u32) -> (u32, u32, bool) {
        let mut x = a;
        let mut y = b;
        let changed = rebalance(&mut x, &mut y, n);
        (x, y, changed)
    }

    pub fn compare(a: Symbol, b: Symbol) -> (bool, bool, bool) {
        (a < b, a == b, a > b)
    }

    pub fn by_address(a: Address, b: Address) -> (bool, bool) {
        (a.cmp(&b).is_le(), a.gt(&b))
    }

    pub fn labels(e: Env, x: BytesN<N>, y: BytesN<N>) -> Bytes {
        let first = x.to_array();
        let second = y.to_array();
        if first <= second {
            Bytes::from_slice(&e, config::FIRST.as_bytes())
        } else {
            Bytes::from_slice(&e, b"last")
        }
    }

    pub fn prefer(a: Vec<i32>, b: Vec<i32>, i: Map<i32, u32>, j: Map<i32, u32>) -> (bool, bool) {
        (a < b, i >= j)
    }

    pub fn keys(cost: i32, old: i32, x: u32, y: u32) -> (bool, bool) {
        let newer = (cost, x);
        let before = (old, y);
        (newer < before, newer.partial_cmp(&before).unwrap().is_gt())
    }

    pub fn indices(e: Env, use_last: bool, x: u32, y: u32) -> u32 {
        let idx = if use_last { 1 } else { 0 };
        let mut values = Vec::<u32>::new(&e);
        values.push_back(x);
        values.push_back(y);
        values.get(idx).unwrap()
    }

    pub fn deltas(a: i128, b: i128) -> (i128, i128, i128) {
        let scale = 997;
        let zero = 0;
        let adjusted = |x: i128| {
            if x > zero {
                scale * x
            } else {
                1000 * x
            }
        };
        let first = adjusted(a);
        let second = adjusted(b);
        let mut calls = 0i128;
        let mut offset = move |x: i128| {
            calls += 1;
            x + calls
        };
        let value = Some(first).map(&mut offset).unwrap();
        (value, offset(second), calls)
    }
}
