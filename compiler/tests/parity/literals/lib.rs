#![no_std]
use soroban_sdk::{
    bytes, bytesn, contract, contractimpl, contracttype, symbol_short, Bytes, BytesN, Env, FromVal,
    IntoVal, Symbol, TryFromVal, TryIntoVal, Val, Vec,
};

const MODE: Symbol = symbol_short!("MODE");

#[contracttype]
#[derive(Clone)]
pub struct Record {
    pub price: u32,
}

#[contracttype]
#[derive(Clone)]
pub enum Offer {
    None,
    Active(Record),
}

#[contracttype]
#[derive(Clone)]
pub enum Update {
    Set(Offer, u32),
}

#[contract]
pub struct Literals;

#[contractimpl]
impl Literals {
    pub fn buffers(e: Env) -> (Bytes, Bytes, Bytes, BytesN<3>, BytesN<2>) {
        let mut empty = bytes!(&e);
        empty.append(&bytes!(&e));
        let binary = bytes!(&e, 0b00000001_00001111);
        let list = bytes!(&e, [0, 3, 255]);
        (
            empty,
            binary,
            list,
            bytesn!(&e, 0x000ab),
            bytesn!(&e, [3, 4]),
        )
    }

    pub fn generated(e: Env) -> BytesN<32> {
        bytesn!(
            &e,
            0x00112233445566778899aabbccddeeff0123456789abcdef0123456789abcdef
        )
    }

    pub fn temporary(v: Vec<u32>) -> (Option<u32>, Vec<u32>) {
        (v.clone().pop_back(), v)
    }

    pub fn record(v: Vec<Record>) -> bool {
        v.try_first().is_ok()
    }

    pub fn offer(v: Vec<Offer>) -> bool {
        v.try_first().is_ok()
    }

    pub fn update_valid(e: Env, raw: Val) -> bool {
        Update::try_from_val(&e, &raw).is_ok()
    }

    pub fn qualified(e: Env, raw: Val) -> Option<Val> {
        let item = <Update as TryFromVal<Env, Val>>::try_from_val(&e, &raw).ok()?;
        let encoded = <Update as IntoVal<Env, Val>>::into_val(&item, &e);
        let copy = <Update as FromVal<Env, Val>>::from_val(&e, &encoded);
        <Update as TryIntoVal<Env, Val>>::try_into_val(&copy, &e).ok()
    }

    pub fn defaults(e: Env) {
        let s = e.storage();
        s.instance().set(&MODE, &0);
        s.persistent().set(&MODE, &1);
        s.temporary().set::<_, u32>(&MODE, &2);
    }

    pub fn active(e: Env) -> i32 {
        e.storage().persistent().get(&MODE).unwrap_or_default()
    }

    pub fn empty(_: Env) -> Val {
        Val::default()
    }
}
