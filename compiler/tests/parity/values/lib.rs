#![no_std]
use soroban_sdk::xdr::{ScVal, ScValType};
use soroban_sdk::{
    contract, contractimpl, Bytes, BytesN, Duration, Env, String, Symbol, Timepoint, Val,
};

#[contract]
pub struct Values;

#[contractimpl]
impl Values {
    pub fn immediates(n: u32, i: i32, b: bool) -> (Val, Val, Val, Val) {
        (
            Val::from_u32(n).to_val(),
            Val::from_i32(i).to_val(),
            Val::from_bool(b).to_val(),
            Val::from_void().to_val(),
        )
    }

    pub fn inspect(bits: u64, other: u64) -> (u64, u32, bool, bool, bool) {
        let word = Val::from_payload(bits);
        (
            word.get_payload(),
            word.get_tag() as u32,
            word.is_object(),
            word.is_good(),
            word.shallow_eq(&Val::from_payload(other)),
        )
    }

    pub fn represent(n: u32) -> (bool, bool, bool, bool, bool, bool) {
        (
            Val::can_represent_scval_type(ScValType::Vec),
            Val::can_represent_scval_type(ScValType::LedgerKeyNonce),
            Val::can_represent_scval(&ScVal::U32(n)),
            Val::can_represent_scval(&ScVal::Vec(None)),
            Val::can_represent_scval_recursive(&ScVal::Map(None)),
            Val::can_represent_scval_recursive(&ScVal::Void),
        )
    }

    pub fn classify(value: Val) -> (bool, bool, bool) {
        (value.is_void(), value.is_true(), value.is_false())
    }

    pub fn text(e: Env, s: String) -> (String, String, Bytes, bool, u32) {
        let greeting = String::from_str(&e, "Olá, 世界");
        let input: &[u8] = b"\xff\0";
        let raw = String::from_bytes(s.env(), input);
        (greeting, raw, s.to_bytes(), s.is_empty(), s.len())
    }

    pub fn string_val(e: Env, s: String) -> (Val, Val, Bytes) {
        let mut data = [0u8; 4];
        s.copy_into_slice(&mut data);
        (*s.as_val(), s.to_val(), Bytes::from_slice(&e, &data))
    }

    pub fn symbols(e: Env, s: Symbol) -> (Symbol, Symbol, Val, Val, Val) {
        let short = Symbol::new(&e, "A0_");
        let long = Symbol::new(&e, "longer_than_nine");
        (
            short,
            long,
            *s.as_val(),
            s.to_val(),
            s.to_symbol_val().to_val(),
        )
    }

    pub fn clock(e: Env, timestamp: u64, seconds: u64) -> (Timepoint, Duration, u64, u64) {
        let at = Timepoint::from_unix(&e, timestamp);
        let span = Duration::from_seconds(&e, seconds);
        (at.clone(), span.clone(), at.to_unix(), span.to_seconds())
    }

    pub fn instant(at: Timepoint) -> (Val, Val, Val, u64) {
        (
            *at.as_val(),
            at.to_val(),
            at.to_val_type().to_val(),
            at.env().ledger().timestamp(),
        )
    }

    pub fn period(span: Duration) -> (Val, Val, Val, BytesN<32>) {
        (
            *span.as_val(),
            span.to_val(),
            span.to_val_type().to_val(),
            span.env().ledger().network_id(),
        )
    }
}
