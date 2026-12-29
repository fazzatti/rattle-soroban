#![no_std]
extern crate alloc;
use alloc::{vec, vec::Vec as Buffer};
use soroban_sdk::{contract, contractimpl, Bytes, Env, Vec};

#[contract]
pub struct Backlog;

#[contractimpl]
impl Backlog {
    pub fn count(n: u32) -> u32 {
        assert!(n <= 4);
        let mut work = alloc::vec![];
        (0..n).for_each(|i| work.push(i));
        work.len() as u32
    }

    pub fn undo(xs: Vec<u32>, at: u32, replace: u32) -> (u32, Option<u32>, u32) {
        assert!(xs.len() <= 4);
        let mut jobs = xs.iter().collect::<Buffer<_>>();
        jobs.insert(at as usize, replace);
        let first = jobs.swap_remove(0);
        let last = jobs.pop();
        let rest = jobs
            .into_iter()
            .fold(0u32, |s, n| s.wrapping_mul(7).wrapping_add(n));
        (first, last, rest)
    }

    pub fn split(a: u32, b: u32, c: u32, n: u32) -> (u32, u32, u32) {
        let mut head = Buffer::from([a, b, c]);
        let mut tail = head.split_off(n as usize);
        let backup = tail.clone();
        head.append(&mut tail);
        head.truncate(2);
        head.extend_from_slice(&backup);
        let total = head
            .iter()
            .fold(0u32, |s, &x| s.wrapping_mul(5).wrapping_add(x));
        (total, tail.len() as u32, head.len() as u32)
    }

    pub fn bytes(n: u32) -> (u32, u32, u32) {
        let mut bytes: Buffer<u8> = vec![0; 2];
        bytes.push(n as u8);
        bytes.insert(0, 255);
        let old = bytes.remove(1);
        let mut out = bytes.as_slice().to_vec();
        out[1] = out[2].wrapping_add(1);
        out.extend([1u8, 2]);
        bytes.clear();
        (old as u32, out[1] as u32, out.len() as u32)
    }

    pub fn snapshot(env: Env, src: Bytes, tail: u32) -> (Bytes, Bytes) {
        let mut copy = src.to_alloc_vec();
        if !copy.is_empty() {
            copy[0] ^= 255;
        }
        copy.push(tail as u8);
        (src, Bytes::from_slice(&env, &copy))
    }
}
