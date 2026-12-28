#![no_std]
use soroban_sdk::{contract, contractimpl, Bytes, BytesN, Env, Vec};

fn read<T: Copy, const N: usize>(items: &[T; N], pos: u32) -> Option<T> {
    items.get(pos as usize).copied()
}

#[contract]
pub struct Arrays;

#[contractimpl]
impl Arrays {
    pub fn quotes(a: i64, b: i64, c: i64, i: u32) -> (Option<i64>, bool, i64, i64) {
        let row = [a, b, c];
        (read(&row, i), row.contains(&0), row[0], row[2])
    }

    pub fn pick(a: u32, b: u32, i: u32) -> u32 {
        [a, b][i as usize]
    }

    pub fn update(a: u32, b: u32, i: u32, v: u32) -> (u32, u32) {
        let mut row = [a, b];
        row[i as usize] += v;
        let [first, second] = row;
        (first, second)
    }

    pub fn reorder(e: Env, a: u32, b: u32, i: u32, j: u32) -> Vec<u32> {
        let mut row = [a, b, 0];
        row.swap(i as usize, j as usize);
        row.reverse();
        Vec::from_array(&e, row)
    }

    pub fn codes(e: Env, x: u32, y: u32, index: u32) -> BytesN<4> {
        let mut data = [0u8; 4];
        data[index as usize] = x as u8;
        data[2] ^= y as u8;
        BytesN::from_array(&e, &data)
    }

    pub fn packet(e: Env, x: u32, y: u32) -> (Bytes, BytesN<3>) {
        (
            Bytes::from_slice(&e, &[0, x as u8, y as u8]),
            BytesN::from_array(&e, &[x as u8; 3]),
        )
    }

    pub fn series(base: u32, step: u32) -> u32 {
        let a: [u32; 3] =
            core::array::from_fn(|i| base.wrapping_add((i as u32).wrapping_mul(step)));
        let squares = a.map(|x| x.wrapping_mul(x));
        squares.into_iter().fold(0u32, |sum, x| sum.wrapping_add(x))
    }

    pub fn digest(key: u32) -> u32 {
        let mut page = [0u32; 4];
        page.fill(key);
        page.iter()
            .copied()
            .rev()
            .fold(0u32, |sum, x| sum.rotate_left(1) ^ x)
    }

    pub fn select(a: u32, b: u32, min: u32) -> u32 {
        let row = [a, b];
        row.iter()
            .filter(|&&v| v >= min)
            .fold(0u32, |sum, v| sum.wrapping_add(*v))
    }
}
