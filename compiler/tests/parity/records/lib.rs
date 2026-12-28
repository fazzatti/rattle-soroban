#![no_std]
use soroban_sdk::{
    contract, contractimpl, contracttype, symbol_short, BytesN, Env, Map, String, Symbol, Val, Vec,
};

#[contracttype]
#[derive(Clone)]
pub struct Receipt {
    pub note: Option<Symbol>,
    pub amount: u32,
}

#[contracttype]
#[derive(Clone)]
pub struct Transfer {
    pub to: Receipt,
    pub from: Receipt,
}

#[contracttype]
#[derive(Clone)]
pub enum Operation {
    Submitted(Receipt),
    Paused,
}

#[contract]
pub struct Records;

#[contractimpl]
impl Records {
    pub fn echo(item: Receipt) -> Receipt {
        item
    }

    pub fn label(item: Receipt) -> Option<Symbol> {
        item.note
    }

    pub fn transfer(item: Transfer) -> Transfer {
        item
    }

    pub fn tuple(item: (Receipt, u32)) -> (Receipt, u32) {
        item
    }

    pub fn operation(item: Operation) -> Operation {
        item
    }

    pub fn first(items: Vec<Receipt>) -> Option<Receipt> {
        items.try_first().unwrap_or(None)
    }

    pub fn list(items: Vec<Receipt>) -> Vec<Receipt> {
        items
    }

    pub fn change(item: (Receipt, u32), reset: bool) -> (Receipt, u32) {
        let mut next = item;
        next.0.amount += {
            next.1 = next.0.amount;
            if reset {
                next.0.amount = 0;
            }
            1
        };
        next
    }

    pub fn reserve(e: Env, receipt: Receipt, n: u32) -> u32 {
        let s = e.storage().persistent();
        let key = Operation::Submitted(receipt.clone());
        s.set(&key, &n);
        s.get(&(symbol_short!("Submitted"), receipt)).unwrap()
    }

    pub fn by_parts(e: Env, key: Vec<Val>) -> Option<u32> {
        e.storage().persistent().get(&key)
    }

    pub fn index(e: Env, receipt: Receipt, reviewed: bool) {
        e.storage().persistent().set(&receipt, &reviewed);
    }

    pub fn by_fields(e: Env, fields: Map<Symbol, Val>) -> Option<bool> {
        e.storage().persistent().get(&fields)
    }

    pub fn replace(e: Env, key: u32, other: Val, n: u32) -> u32 {
        let s = e.storage().instance();
        s.set(&key, &1u32);
        s.set(&other, &n);
        s.get(&key).unwrap()
    }

    pub fn label_keys(e: Env, code: BytesN<4>, n: u32) -> (u32, u32) {
        let bucket = e.storage().temporary();
        let name = "Code";
        let raw = code.to_array();
        bucket.set(&name, &n);
        bucket.set(&raw, &7u32);
        let stored: u32 = bucket.get(&String::from_str(&e, name)).unwrap();
        let view = &raw[..];
        let other: u32 = bucket.get(&view).unwrap();
        (stored, other)
    }
}
