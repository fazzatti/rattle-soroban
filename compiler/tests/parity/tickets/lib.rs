#![no_std]
use soroban_sdk::{contract, contractimpl};

enum Ticket {
    Closed,
    Active { remaining: u32, redeemed: u32 },
    Frozen(u32),
}

impl Ticket {
    fn redeem(&mut self, requested: u32) {
        if let Self::Active {
            remaining,
            redeemed,
        } = self
        {
            let amount = requested.min(*remaining);
            *remaining -= amount;
            *redeemed += amount;
        }
    }

    fn summary(self) -> (u32, u32) {
        match self {
            Self::Closed => (0, 0),
            Self::Frozen(balance) => (balance, 0),
            Self::Active {
                remaining,
                redeemed,
            } => (remaining, redeemed),
        }
    }
}

#[repr(u32)]
enum Status {
    Closed = 0,
    Active = 7,
    Frozen,
}

#[contract]
pub struct Tickets;

#[contractimpl]
impl Tickets {
    pub fn settle(balance: u32, requested: u32, kind: u32) -> (u32, u32) {
        let mut ticket = match kind {
            1 => Ticket::Active {
                remaining: balance,
                redeemed: 0,
            },
            2 => Ticket::Frozen(balance),
            _ => Ticket::Closed,
        };
        ticket.redeem(requested);
        ticket.summary()
    }

    pub fn status(open: bool, frozen: bool) -> u32 {
        let state = if !open {
            Status::Closed
        } else if frozen {
            Status::Frozen
        } else {
            Status::Active
        };
        state as u32
    }
}
