#![no_std]
use soroban_sdk::{contract, contractimpl};

trait Debit {
    fn remaining(&self) -> u32;
    fn charge(&mut self, units: u32);
    fn close(self) -> u32;

    fn limit() -> u32 {
        10
    }

    fn spend(&mut self, requested: u32) -> u32 {
        self.charge(requested.min(Self::limit()));
        self.remaining()
    }
}

struct Allowance(u32);

impl Debit for Allowance {
    fn remaining(&self) -> u32 {
        self.0
    }

    fn charge(&mut self, units: u32) {
        self.0 = self.0.saturating_sub(units);
    }

    fn close(self) -> u32 {
        self.0
    }
}

struct Reserve {
    balance: u32,
}

impl Debit for Reserve {
    fn remaining(&self) -> u32 {
        self.balance
    }

    fn charge(&mut self, units: u32) {
        self.balance = self.balance.saturating_sub(units);
    }

    fn close(self) -> u32 {
        self.balance
    }

    fn limit() -> u32 {
        3
    }
}

fn apply<T: Debit>(account: &mut T, requested: u32) -> u32 {
    account.spend(requested)
}

#[contract]
pub struct Dispatch;

#[contractimpl]
impl Dispatch {
    pub fn spend(start: u32, requested: u32) -> (u32, u32) {
        let mut allowance = Allowance(start);
        let mut reserve = Reserve { balance: start };
        let remaining = apply(&mut allowance, requested);
        apply(&mut reserve, requested);
        (remaining, <Reserve as Debit>::close(reserve))
    }

    pub fn limits(start: u32) -> (u32, u32) {
        let allowance = Allowance(start);
        let reserve = Reserve { balance: start };
        let first = Debit::remaining(&allowance).min(Allowance::limit());
        let second = Debit::remaining(&reserve).min(<Reserve as Debit>::limit());
        (first, second)
    }
}
