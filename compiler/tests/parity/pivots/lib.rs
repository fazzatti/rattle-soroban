#![no_std]
use core::slice::GetDisjointMutError::{IndexOutOfBounds, OverlappingIndices};
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Pivots;

#[contractimpl]
impl Pivots {
    pub fn pivot(a: u32, b: u32, c: u32, k: u32) -> (u32, u32, u32, u32, u32, u32) {
        let mut row = [a, b, c, a];
        let (lo, p, hi) = row.select_nth_unstable(k as usize);
        let value = *p;
        let widths = (lo.len() * 10 + hi.len()) as u32;
        lo.reverse();
        *p ^= 8;
        hi.reverse();
        (row[0], row[1], row[2], row[3], value, widths)
    }

    pub fn flip(a: u32, b: u32, c: u32, k: u32, n: u32) -> (u32, u32, u32, u32, u32) {
        let mut row = [a, b, c];
        let mut calls = 0u32;
        let view = &mut row[..n as usize];
        let chosen = *view
            .select_nth_unstable_by(k as usize, |x, y| {
                calls += 1;
                y.cmp(x)
            })
            .1;
        (row[0], row[1], row[2], chosen, calls)
    }

    pub fn buckets(a: u32, b: u32, c: u32, k: u32) -> (u32, u32, u32, u32) {
        let mut row = [a, b, c];
        let mut trace = 0u32;
        let (_, v, _) = row.select_nth_unstable_by_key(k as usize, |x| {
            let key = *x % 3;
            trace = trace * 3 + key;
            key
        });
        *v ^= 1;
        (row[0], row[1], row[2], trace)
    }

    pub fn assign(i: u32, j: u32, k: u32) -> (u32, u32, u32, u32) {
        let mut row = [3u32, 5, 7];
        let code = match row.get_disjoint_mut([i as usize, j as usize, k as usize]) {
            Ok([x, y, z]) => {
                *x += 1;
                *y += 2;
                *z += 4;
                0u32
            }
            Err(IndexOutOfBounds) => 1,
            Err(OverlappingIndices) => 2,
        };
        (row[0], row[1], row[2], code)
    }

    pub fn edge(a: u32, b: u32, c: u32, d: u32) -> (u32, u32, u32, u32, u32) {
        let mut row = [1u32, 2, 3, 4];
        let code = match row.get_disjoint_mut([a as usize..b as usize, c as usize..d as usize]) {
            Ok([x, y]) => {
                x.reverse();
                y.fill(9);
                0u32
            }
            Err(IndexOutOfBounds) => 1,
            Err(OverlappingIndices) => 2,
        };
        (row[0], row[1], row[2], row[3], code)
    }

    pub fn closed(a: u32, b: u32, c: u32, d: u32) -> (u32, u32, u32, u32) {
        let mut row = [5u32, 6, 7];
        let code = row
            .get_disjoint_mut([a as usize..=b as usize, c as usize..=d as usize])
            .map(|[x, y]| {
                x.fill(8);
                y.fill(9);
                0u32
            })
            .unwrap_or(1);
        (row[0], row[1], row[2], code)
    }
}
