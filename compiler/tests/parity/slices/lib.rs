#![no_std]
use soroban_sdk::{contract, contractimpl, Bytes, Env, Vec};

#[contract]
pub struct Slices;

#[contractimpl]
impl Slices {
    pub fn adjust(a: u32, b: u32, rate: u32) -> (u32, u32, u32, u32, u32) {
        let mut row = [a, b];
        let before = row.each_ref().map(|v| *v);
        let edited = row.each_mut().map(|v| {
            *v = v.saturating_add(rate);
            *v
        });
        let total = edited
            .as_slice()
            .iter()
            .copied()
            .fold(0u32, |n, v| n.saturating_add(v));
        row.as_mut_slice().reverse();
        (before[0], before[1], row[0], row[1], total)
    }

    pub fn swap(a: u32, b: u32, c: u32) -> (u32, u32, u32) {
        let mut row = [a, b, c];
        let [x, _, z] = row.each_mut();
        core::mem::swap(x, z);
        let [x, y, z] = row.each_ref();
        (*x, *y, *z)
    }

    pub fn window(lo: u32, hi: u32) -> (Option<u32>, Option<u32>, u32, bool, bool) {
        let row = [2u32, 3, 5, 7];
        let selected = &row[lo as usize..hi as usize];
        (
            selected.first().copied(),
            selected.last().copied(),
            selected.len() as u32,
            selected.is_empty(),
            selected.contains(&5),
        )
    }

    pub fn lookup(lo: u32, hi: u32) -> (Option<u32>, Option<u32>) {
        let row = [2u32, 3, 5, 7];
        (
            row.get(lo as usize..=hi as usize).map(|s| s.len() as u32),
            row.get(lo as usize).copied(),
        )
    }

    pub fn edges(a: u32, b: u32, i: u32) -> (u32, u32, u32, bool) {
        let mut xs = [a, 0u32, b];
        let x = xs.first_mut().unwrap();
        *x = x.saturating_sub(1);
        let y = xs.last_mut().unwrap();
        *y = y.saturating_add(1);
        let found = if let Some(v) = xs.get_mut(i as usize) {
            *v = 8;
            true
        } else {
            false
        };
        (xs[0], xs[1], xs[2], found)
    }

    pub fn rotate(e: Env, k: u32, right: bool) -> Vec<u32> {
        let mut row = [2u32, 3, 5, 7];
        if right {
            row.rotate_right(k as usize);
        } else {
            row.rotate_left(k as usize);
        }
        Vec::from_array(&e, row)
    }

    pub fn shift(e: Env, start: u32, end: u32, dest: u32) -> Bytes {
        let mut data = [2u8, 3, 5, 7];
        data.copy_within(start as usize..end as usize, dest as usize);
        Bytes::from_slice(&e, &data)
    }

    pub fn exchange(e: Env, i: u32) -> (Vec<u32>, Vec<u32>) {
        let mut rate = [1u32, 2, 3, 4];
        let mut other = [6u32, 7];
        let window = &mut rate[i as usize..i as usize + 2usize];
        window.swap_with_slice(&mut other);
        (Vec::from_array(&e, rate), Vec::from_array(&e, other))
    }

    pub fn replace(e: Env, n: u32) -> Vec<u32> {
        let mut a = [1u32, 2];
        let mut b = [0u32; 3];
        let mut next = 5u32;
        b.fill_with(|| {
            next += 1;
            next
        });
        a.clone_from_slice(&b[..n as usize]);
        let tail = &mut b[1..];
        tail.copy_from_slice(&a);
        Vec::from_array(&e, b)
    }

    pub fn trim(a: u32, b: u32) -> (bool, bool, u32, u32) {
        let data = [a, 2u32, b];
        let prefix = [1u32, 2];
        let suffix = [3u32];
        (
            data.starts_with(&prefix),
            data.ends_with(&suffix),
            data.strip_prefix(&prefix).map_or(0, |part| part[0]),
            data.strip_suffix(&suffix).map_or(0, |part| part[0]),
        )
    }

    pub fn mark(e: Env, start: u32, end: u32) -> Bytes {
        let mut packet = [1u8, 2, 3, 4];
        if let Some(items) = packet.get_mut(start as usize..end as usize) {
            items.fill(8u8);
        }
        Bytes::from_slice(&e, &packet)
    }
}
