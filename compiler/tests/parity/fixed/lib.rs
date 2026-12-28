#![no_std]
use soroban_sdk::{contract, contractimpl, Bytes, BytesN, ConversionError, Env, String, Val};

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

    pub fn header(data: Bytes) -> (Option<BytesN<4>>, Option<u32>) {
        let fixed = BytesN::<4>::try_from(&data).ok();
        let raw: Result<[u8; 4], ConversionError> = data.try_into();
        let code = match raw {
            Ok(array) => Some(u32::from_be_bytes(array)),
            Err(_) => None,
        };
        (fixed, code)
    }

    pub fn widths(data: Bytes) -> (bool, bool, bool, bool) {
        let a = <[u8; 32]>::try_from(&data);
        let b: Result<BytesN<32>, _> = (&data).try_into();
        let c = BytesN::<32>::try_from(data.clone());
        let d = TryInto::<[u8; 0]>::try_into(data);
        (a.is_ok(), b.is_ok(), c.is_ok(), d.is_ok())
    }

    pub fn stamp(data: BytesN<4>) -> (Bytes, u32, u32, Val) {
        let bytes = Bytes::from(&data);
        let first = <[u8; 4]>::from(&data);
        let second: [u8; 4] = data.clone().into();
        let word: Val = data.into();
        (
            bytes,
            u32::from_be_bytes(first),
            u32::from_be_bytes(second),
            word,
        )
    }

    pub fn checked(data: Bytes) -> BytesN<4> {
        data.try_into().unwrap()
    }

    pub fn text(data: Bytes) -> (String, Bytes, Val) {
        let s = String::from(&data);
        let copied = Bytes::from(&s);
        let word: Val = s.clone().into();
        (s, copied, word)
    }
}
