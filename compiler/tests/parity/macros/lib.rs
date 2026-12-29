#![no_std]
use soroban_sdk::{contract, contractimpl, symbol_short, Env, Symbol};

const HIGH: Symbol = symbol_short!("high");

macro_rules! schedules {
    ($($name:ident => $charge:literal),+ $(,)?) => {
        $(
            fn $name(total: u32) -> u32 {
                total.saturating_sub($charge)
            }
        )+
    };
}

schedules!(local => 3, remote => 11,);

macro_rules! total {
    ($($part:expr),* $(,)?) => {{
        let mut subtotal = 0u32;
        $(subtotal = subtotal.saturating_add($part);)*
        subtotal
    }};
}

macro_rules! larger {
    ($first:expr, $second:expr) => { $first.max($second) };
    ($first:expr, $($more:expr),+) => {
        $first.max(larger!($($more),+))
    };
}

macro_rules! high {
    (read $env:ident) => {
        $env.storage().instance().get::<_, u32>(&HIGH).unwrap_or(0)
    };
    (save $env:ident, $amount:expr) => {
        $env.storage().instance().set(&HIGH, &$amount)
    };
}

#[contract]
pub struct Fare;

#[contractimpl]
impl Fare {
    pub fn fees(subtotal: u32, extra: u32) -> (u32, u32, u32) {
        let amount = total!(subtotal, extra, 2u32,);
        (local(amount), remote(amount), subtotal)
    }

    pub fn snapshot(a: u32, b: u32) -> (u32, u32, u32) {
        let current = a;
        macro_rules! earlier {
            () => {
                current
            };
        }
        let current = b;
        (earlier!(), current, larger!(earlier!(), current, 1u32))
    }

    pub fn record(e: Env, value: u32) -> u32 {
        let next = larger!(high!(read e), value);
        high!(save e, next);
        next
    }
}
