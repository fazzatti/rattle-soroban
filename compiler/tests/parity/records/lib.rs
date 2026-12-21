#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype, Symbol, Vec};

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
}
