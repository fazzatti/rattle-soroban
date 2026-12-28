#![no_std]
extern crate alloc;
use soroban_sdk::{contract, contractimpl};

enum Slot<T> {
    Empty,
    Packed { value: T },
}

type Selection<T> = Slot<T>;

impl<T> Slot<T> {
    fn fill(&mut self, value: T) {
        *self = Self::Packed { value };
    }

    fn take(self, fallback: T) -> T {
        match self {
            Self::Packed { value } => value,
            Self::Empty => fallback,
        }
    }
}

enum Parcel {
    Single(u32),
    Bundle(alloc::vec::Vec<Self>),
}

impl Parcel {
    fn last(self) -> u32 {
        match self {
            Self::Single(value) => value,
            Self::Bundle(mut items) => match items.pop() {
                Some(Self::Single(value)) => value,
                _ => 0,
            },
        }
    }
}

#[contract]
pub struct Parcels;

#[contractimpl]
impl Parcels {
    pub fn select(first: u32, next: u32, replace: bool) -> (u32, bool) {
        let mut value: Selection<u32> = Slot::Empty;
        let mut flag = Slot::<bool>::Empty;
        if replace {
            value.fill(next);
            flag.fill(true);
        }
        (value.take(first), flag.take(false))
    }

    pub fn last(first: u32, next: u32, paired: bool) -> u32 {
        let parcel = if paired {
            Parcel::Bundle(alloc::vec![Parcel::Single(first), Parcel::Single(next)])
        } else {
            Parcel::Single(first)
        };
        parcel.last()
    }
}
