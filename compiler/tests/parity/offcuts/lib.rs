#![no_std]
use soroban_sdk::{contract, contractimpl};
#[contract]
pub struct Offcuts;

#[contractimpl]
impl Offcuts {
    pub fn shared(i: u32, j: u32) -> (u32, u32, u32, u32, u32) {
        let values = [2u32, 3, 5, 7];
        let mut rest = values.as_slice();
        let left = rest
            .split_off(..i as usize)
            .map(|v| v.len() as u32)
            .unwrap_or(9);
        let right = rest
            .split_off(j as usize..)
            .map(|v| v.len() as u32)
            .unwrap_or(9);
        let x = rest.split_off_first().copied().unwrap_or(0);
        let y = rest.split_off_last().copied().unwrap_or(0);
        (left, right, x, y, rest.len() as u32)
    }

    pub fn both(i: u32, j: u32) -> (u32, u32, u32, u32, u32) {
        let mut values = [3u32, 5, 7, 9];
        let mut rest = values.as_mut_slice();
        if let Some(front) = rest.split_off_mut(..=i as usize) {
            front.reverse();
        }
        if let Some(back) = rest.split_off_mut(j as usize..) {
            back.fill(0);
        }
        let left = rest.len() as u32;
        if let Some(x) = rest.split_off_first_mut() {
            *x += 1;
        }
        if let Some(y) = rest.split_off_last_mut() {
            *y += 2;
        }
        (values[0], values[1], values[2], values[3], left)
    }

    pub fn inside(a: u32, b: u32, c: u32) -> (u32, u32, u32) {
        let mut data = [9u32, a, b, c, 3];
        let mut view = &mut data[1..4];
        let start = view.split_off_first_mut().unwrap();
        let end = view.split_off_last_mut().unwrap();
        let middle = view.split_off_mut(..1).unwrap();
        *end = *start;
        *start = middle[0];
        middle[0] = *start ^ *end;
        (data[1], data[2], data[3])
    }

    pub fn trim(n: u32, k: u32) -> (u32, u32, u32) {
        let v = [12u32, 14, 16];
        let mut tail = &v[..n as usize];
        let front = tail
            .split_off(..=k as usize)
            .map(|slice| slice.len() as u32)
            .unwrap_or(4);
        let x = tail.split_off_last().copied().unwrap_or(0);
        (front, tail.len() as u32, x)
    }
}
