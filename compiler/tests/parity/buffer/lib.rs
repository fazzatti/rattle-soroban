#![no_std]
use core::ops::Bound::{Excluded, Included};
use soroban_sdk::{contract, contractimpl, Bytes, BytesN, Env, String, Val};

#[contract]
pub struct Buffer;

#[contractimpl]
impl Buffer {
    pub fn trim(data: Bytes, start: u32, end: u32) -> Bytes {
        let edge = (Excluded(start), Included(end));
        data.slice(edge)
    }

    pub fn prefix(e: Env, len: u32) -> Bytes {
        let mut output = Bytes::new(&e);
        output.copy_from_slice(0, &b"SORO"[..len as usize]);
        output
    }

    pub fn compose(e: Env, n: u32) -> Bytes {
        let mut b = Bytes::new(&e);
        b.push_back(n as u8);
        let other = Bytes::from_array::<2>(b.env(), &[20, 30]);
        b.append(&other);
        b.insert(1, 10);
        b.set(2, 21);
        b.extend_from_array::<2>(&[2u8; 2]);
        b.extend_from_slice(b"ab");
        b
    }

    pub fn splice(e: Env, input: Bytes, i: u32) -> Bytes {
        let mut b = input;
        b.insert_from_bytes(i, Bytes::from_slice(&e, b"x"));
        b.insert_from_slice(i, b"yz");
        b.insert_from_array::<2>(i, &[1, 2]);
        b
    }

    pub fn overwrite(input: Bytes, i: u32) -> Bytes {
        let mut b = input;
        b.copy_from_slice(i, &[255, 3]);
        b
    }

    pub fn apply_patch(input: Bytes, i: u32, patch: Bytes) -> Bytes {
        let temp = patch.to_buffer::<8>();
        let mut output = input;
        output.copy_from_slice(i, temp.as_slice());
        output
    }

    pub fn copy(e: Env, b: Bytes) -> BytesN<4> {
        let mut data = [0u8; 4];
        b.copy_into_slice(&mut data);
        BytesN::from_array(&e, &data)
    }

    pub fn buffer(e: Env, b: Bytes) -> Bytes {
        let temp = b.to_buffer::<4>();
        Bytes::from_slice(&e, temp.as_slice())
    }

    pub fn discard(b: Bytes, i: u32) -> (bool, Bytes) {
        let mut v = b;
        let missing = v.remove(i).is_none();
        (missing, v)
    }

    pub fn extract(b: Bytes, i: u32) -> (Bytes, u32) {
        let mut v = b;
        v.remove_unchecked(i);
        let n = v.pop_back_unchecked();
        (v, n as u32)
    }

    pub fn pop(b: Bytes) -> (Bytes, u32) {
        let mut v = b;
        let n = v.pop_back().unwrap_or(7);
        (v, n as u32)
    }

    pub fn inspect(b: Bytes, i: u32) -> (bool, u32, u32, u32, u32) {
        (
            b.is_empty(),
            b.len(),
            b.first().unwrap_or(1) as u32,
            b.get(i).unwrap_or(2) as u32,
            b.last().unwrap_or(3) as u32,
        )
    }

    pub fn at(b: Bytes, i: u32) -> (u32, u32, u32) {
        (
            b.first_unchecked() as u32,
            b.get_unchecked(i) as u32,
            b.last_unchecked() as u32,
        )
    }

    pub fn cut(b: Bytes, i: u32) -> Bytes {
        b.slice(..i)
    }

    pub fn sum(b: Bytes) -> u32 {
        assert!(b.len() <= 8);
        let mut out = 0u32;
        for n in b.iter() {
            out += n as u32;
        }
        out
    }

    pub fn views(b: Bytes) -> (Val, Val, String) {
        (*b.as_val(), b.to_val(), b.to_string())
    }
}
