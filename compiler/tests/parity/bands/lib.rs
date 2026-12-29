#![no_std]
use soroban_sdk::{contract, contractimpl};
#[contract]
pub struct Bands;

#[contractimpl]
impl Bands {
    pub fn widths(a: u32, b: u32, sep: u32) -> (u32, u32) {
        let data = [a, 0u32, b];
        let x = data
            .split(|v| *v == sep)
            .fold(0u32, |s, p| s * 10 + p.len() as u32 + 1);
        let y = data
            .rsplit(|v| *v == sep)
            .fold(0u32, |s, p| s * 10 + p.len() as u32 + 1);
        (x, y)
    }

    pub fn limit(a: u32, b: u32, n: u32) -> (u32, u32, u32, u32) {
        let data = [a, 0u32, b];
        let mut left = 0u32;
        let mut right = 0u32;
        let f = data
            .splitn(n as usize, |v| {
                left += 1;
                *v == 0
            })
            .fold(0u32, |s, p| s * 10 + p.len() as u32 + 1);
        let g = data
            .rsplitn(n as usize, |v| {
                right += 1;
                *v == 0
            })
            .fold(0u32, |s, p| s * 10 + p.len() as u32 + 1);
        (f, g, left, right)
    }

    pub fn grouped(a: u32, b: u32, c: u32) -> (u32, u32, u32) {
        let data = [a, b, c];
        let x = data
            .chunk_by(|a, b| a <= b)
            .fold(0u32, |s, p| s * 10 + p.len() as u32);
        let y = data
            .split_inclusive(|v| *v == b)
            .rev()
            .fold(0u32, |s, p| s * 10 + p.len() as u32);
        let mut calls = 0u32;
        let _ = data
            .split(|v| {
                calls += 1;
                *v == b
            })
            .next();
        (x, y, calls)
    }

    pub fn write(a: u32, b: u32) -> (u32, u32, u32) {
        let mut data = [a, 0u32, b];
        data.split_mut(|v| *v == 0).for_each(|p| p.fill(1));
        data.rsplit_mut(|v| *v == 1).for_each(|p| p.fill(2));
        (data[0], data[1], data[2])
    }

    pub fn turn(a: u32, b: u32, n: u32) -> (u32, u32, u32) {
        let mut data = [a, 0u32, b];
        for p in data.splitn_mut(n as usize, |v| *v == 0) {
            p.reverse();
        }
        for p in data.rsplitn_mut(n as usize, |v| *v == 1) {
            p.reverse();
        }
        (data[0], data[1], data[2])
    }

    pub fn mark(a: u32, b: u32, c: u32) -> (u32, u32, u32) {
        let mut data = [a, b, c];
        for p in data.split_inclusive_mut(|x| *x == b) {
            p[0] ^= 1;
        }
        for p in data.chunk_by_mut(|x, y| x == y) {
            p[0] ^= 2;
        }
        (data[0], data[1], data[2])
    }

    pub fn tails(a: u32, b: u32, n: u32) -> (u32, u32, u32, u32) {
        let data = [a, 0u32, b];
        let mut seen = 0u32;
        let v = data
            .chunk_by(|a, b| {
                seen += 1;
                a == b
            })
            .last()
            .unwrap();
        let (low, high) = data.splitn(n as usize, |v| *v == 0).size_hint();
        (v.len() as u32, seen, low as u32, high.unwrap() as u32)
    }
}
