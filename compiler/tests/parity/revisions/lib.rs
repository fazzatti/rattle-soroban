#![no_std]
use soroban_sdk::{contract, contractimpl};

struct Revision<T> {
    prior: T,
    current: T,
}

impl<T: Copy> Revision<T> {
    fn new(value: T) -> Self {
        Self {
            prior: value,
            current: value,
        }
    }

    fn replace(&mut self, next: T) {
        self.prior = self.current;
        self.current = next;
    }

    fn pair(self) -> (T, T) {
        (self.prior, self.current)
    }
}

struct History<T, const N: usize>([T; N]);

impl<T: Copy, const N: usize> History<T, N> {
    fn at(&self, index: u32) -> T {
        self.0[index as usize]
    }
}

#[contract]
pub struct Revisions;

#[contractimpl]
impl Revisions {
    pub fn update(start: u32, next: u32, enabled: bool) -> (u32, u32, bool, bool) {
        let mut cap = Revision::new(start);
        cap.replace(next);
        let mut flag = Revision::<bool>::new(false);
        flag.replace(enabled);
        let (old_cap, new_cap) = cap.pair();
        let (old_flag, new_flag) = flag.pair();
        (old_cap, new_cap, old_flag, new_flag)
    }

    pub fn choose(first: u32, second: u32, index: u32) -> u32 {
        let history = History([first, second]);
        history.at(index)
    }
}
