#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype};

#[contracttype]
#[derive(Clone)]
pub struct Receipt {
    pub left: u32,
    pub attempts: u32,
}

impl Receipt {
    pub fn grant(mut self, extra: u32) -> Self {
        self.left += extra;
        self
    }
}

struct Limit(u32);

impl Limit {
    fn new(value: u32) -> Self {
        Self(value)
    }

    fn amount(&self) -> u32 {
        self.0
    }
}

struct Budget {
    available: u32,
    attempts: u32,
}

impl Budget {
    fn new(available: u32) -> Self {
        Self {
            available,
            attempts: 0,
        }
    }

    fn amount(&self) -> u32 {
        self.available
    }

    fn debit(&mut self, amount: u32) -> Option<u32> {
        self.attempts += 1;
        self.available = self.available.checked_sub(amount)?;
        Some(self.available)
    }

    fn finish(self) -> Receipt {
        Receipt {
            left: self.available,
            attempts: self.attempts,
        }
    }
}

#[contract]
pub struct Receivers;

#[contractimpl]
impl Receivers {
    pub fn spend(value: u32, request: u32, cap: u32) -> (Receipt, bool) {
        let mut budget = Budget::new(value);
        let accepted = budget.debit(request).is_some();
        let limit = Limit::new(cap);
        let _ = budget.debit(budget.amount().min(limit.amount()));
        (budget.finish(), accepted)
    }

    pub fn grant(receipt: Receipt, extra: u32) -> Receipt {
        receipt.grant(extra)
    }
}
