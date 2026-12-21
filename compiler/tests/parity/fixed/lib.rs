#![no_std]
use soroban_sdk::{contract, contractimpl, Bytes, BytesN, Env, Val};

#[contract]
pub struct Fixed;

#[contractimpl]
impl Fixed {
    pub fn update(b: BytesN<4>, i: u32, n: u32) -> (BytesN<4>, BytesN<4>) {
        let mut copy = b.clone();
        copy.set(i, n as u8);
        (b, copy)
    }

    pub fn inspect(b: BytesN<4>, i: u32) -> (bool, u32, u32, u32, u32) {
        (
            b.is_empty(),
            b.len(),
            b.first().unwrap() as u32,
            b.get(i).unwrap_or(7) as u32,
            b.last().unwrap() as u32,
        )
    }

    pub fn at(b: BytesN<4>, i: u32) -> (u32, u32, u32) {
        (
            b.first_unchecked() as u32,
            b.get_unchecked(i) as u32,
            b.last_unchecked() as u32,
        )
    }

    pub fn sum(b: BytesN<4>) -> u32 {
        let mut total = 0u32;
        for n in b.iter() {
            total += n as u32;
        }
        total
    }

    pub fn arrays(e: Env, b: BytesN<4>) -> (Bytes, BytesN<4>) {
        let mut arr = [0u8; 4];
        b.copy_into_slice(&mut arr);
        (
            Bytes::from_slice(b.env(), &b.to_array()),
            BytesN::from_array(&e, &arr),
        )
    }

    pub fn views(b: BytesN<4>) -> (Val, Val, Bytes, Bytes, Bytes) {
        (
            *b.as_val(),
            b.to_val(),
            b.as_bytes().clone(),
            b.to_bytes(),
            b.into_bytes(),
        )
    }
}
