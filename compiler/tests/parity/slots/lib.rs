#![no_std]
use soroban_sdk::{contract, contractimpl};

trait Slot {
    type Item;

    fn read(&self) -> Self::Item;
    fn write(&mut self, value: Self::Item);

    fn replace(&mut self, value: Self::Item) -> Self::Item {
        let old = self.read();
        self.write(value);
        old
    }
}

struct Cell<T>(T);

impl<T: Copy> Slot for Cell<T> {
    type Item = T;

    fn read(&self) -> T {
        self.0
    }

    fn write(&mut self, value: Self::Item) {
        self.0 = value;
    }
}

fn update<S: Slot>(slot: &mut S, value: S::Item) -> S::Item {
    slot.replace(value)
}

fn increase<S: Slot<Item = u32>>(slot: &mut S, delta: u32) -> u32 {
    let next = slot.read().saturating_add(delta);
    update(slot, next)
}

#[contract]
pub struct Slots;

#[contractimpl]
impl Slots {
    pub fn credit(start: u32, amount: u32) -> (u32, u32) {
        let mut balance = Cell(start);
        let before = increase(&mut balance, amount);
        (before, balance.read())
    }

    pub fn activate(before: bool) -> (bool, bool) {
        let mut enabled = Cell(before);
        let old = update(&mut enabled, true);
        (old, enabled.read())
    }
}
