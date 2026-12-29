#![no_std]
extern crate alloc;
use alloc::boxed::Box;
use soroban_sdk::{contract, contractimpl};

enum Lane<T> {
    Done,
    More(T, Box<Self>),
}

impl<T: Copy> Lane<T> {
    fn current(&self, fallback: T) -> T {
        match self {
            Self::Done => fallback,
            Self::More(value, _) => *value,
        }
    }

    fn set(&mut self, next: T) {
        if let Self::More(value, _) = self {
            *value = next;
        }
    }

    fn advance(self) -> Self {
        match self {
            Self::Done => Self::Done,
            Self::More(_, next) => *next,
        }
    }
}

#[contract]
pub struct Chains;

#[contractimpl]
impl Chains {
    pub fn follow(first: u32, second: u32, skip: bool) -> u32 {
        let tail = Lane::More(second, Box::new(Lane::Done));
        let lane = Lane::More(first, Box::new(tail));
        let active = if skip { lane.advance() } else { lane };
        active.current(0)
    }

    pub fn revise(first: u32, next: u32, apply: bool) -> u32 {
        let mut lane = Box::new(Lane::More(first, Box::new(Lane::Done)));
        if apply {
            lane.set(next);
        }
        lane.current(0)
    }
}
