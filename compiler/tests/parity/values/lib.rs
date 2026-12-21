#![no_std]
use soroban_sdk::{
    contract, contractimpl, Bytes, BytesN, Duration, Env, String, Symbol, Timepoint, Val,
};

#[contract]
pub struct Values;

#[contractimpl]
impl Values {
    pub fn classify(value: Val) -> (bool, bool, bool) {
        (value.is_void(), value.is_true(), value.is_false())
    }

    pub fn text(e: Env, s: String) -> (String, String, Bytes, bool, u32) {
        let greeting = String::from_str(&e, "Olá, 世界");
        let raw = String::from_bytes(s.env(), b"\xff\0");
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
