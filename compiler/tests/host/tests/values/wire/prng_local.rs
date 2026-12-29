#![no_std]

use core::ops::{Bound, RangeBounds};
use soroban_sdk::{
    contract, contractimpl,
    prng::{Fill, Gen, GenLen, GenRange, Prng, Shuffle, ToShuffled},
    Bytes, Env, Vec,
};

struct Ticket(u64);

impl Gen for Ticket {
    fn gen(p: &Prng) -> Self {
        Self(p.gen::<u64>())
    }
}

impl Fill for Ticket {
    fn fill(&mut self, p: &Prng) {
        self.0 = p.gen_range::<u64>(1..=1000);
    }
}

impl GenRange for Ticket {
    type RangeBound = u64;
    fn gen_range(p: &Prng, range: impl RangeBounds<Self::RangeBound>) -> Self {
        Self(p.gen_range::<u64>(range))
    }
}

struct Packet(Bytes);

impl GenLen for Packet {
    type Len = u32;
    fn gen_len(p: &Prng, len: Self::Len) -> Self {
        Self(p.gen_len::<Bytes>(len))
    }
}

#[derive(Clone)]
struct Deck(Vec<u32>);

impl Shuffle for Deck {
    fn shuffle(&mut self, p: &Prng) {
        p.shuffle(&mut self.0);
    }
}

struct Pool(u64);

impl ToShuffled for Pool {
    type Shuffled = u64;
    fn to_shuffled(&self, p: &Prng) -> Self::Shuffled {
        p.gen_range::<u64>(self.0..=self.0 + 5)
    }
}

struct Sample<T>(T, u64);

struct Wrapper<T>(T);

impl<T: Gen> Gen for Wrapper<T> {
    fn gen(p: &Prng) -> Self {
        Self(p.gen::<T>())
    }
}

impl<T: Copy> GenLen for Sample<T> {
    type Len = T;

    fn gen_len(p: &Prng, n: Self::Len) -> Self {
        Self(n, p.gen_range::<u64>(5..=11))
    }
}

impl<T: Copy> Fill for Sample<T> {
    fn fill(&mut self, p: &Prng) {
        self.1 = p.gen_range::<u64>(51..=59);
    }
}

impl<T: Copy + Default> GenRange for Sample<T> {
    type RangeBound = T;

    fn gen_range(p: &Prng, r: impl RangeBounds<Self::RangeBound>) -> Self {
        let first = match r.start_bound() {
            Bound::Included(x) | Bound::Excluded(x) => *x,
            Bound::Unbounded => T::default(),
        };
        Self(first, p.gen_range::<u64>(100..=120))
    }
}

#[contract]
pub struct LocalPrng;

#[contractimpl]
impl LocalPrng {
    pub fn generic(e: Env) -> (u64, u64, u64, u64, u64) {
        let p = e.prng();
        p.seed(Bytes::from_array(&e, &[9u8; 32]));
        let len: <Sample<u64> as GenLen>::Len = 43;
        let mut a = p.gen_len::<Sample<u64>>(len);
        let before = a.1;
        p.fill(&mut a);
        let b: Sample<u64> = p.gen_range(17u64..=22);
        (a.0 + b.0, before, a.1, b.1, p.gen::<Wrapper<u64>>().0)
    }

    pub fn sample(e: Env) -> (u64, u64, u64, Bytes, Vec<u32>, Vec<u32>, Vec<u32>, u64, u64) {
        let p = e.prng();
        p.seed(Bytes::from_array(&e, &[7u8; 32]));
        let mut ticket: Ticket = p.gen();
        let first = ticket.0;
        p.fill(&mut ticket);
        let another = p.gen_range::<Ticket>(11u64..18);
        let bytes: Packet = p.gen_len(5);
        let mut deck = Deck(Vec::from_array(&e, [3u32, 5, 7, 9]));
        let shuffled = deck.to_shuffled(&p);
        let before = deck.0.clone();
        p.shuffle(&mut deck);
        let pool = Pool(40);
        let projected = ToShuffled::to_shuffled(&pool, &p);
        // A missing or reordered draw inside an impl changes this continuation.
        (
            first,
            ticket.0,
            another.0,
            bytes.0,
            before,
            shuffled.0,
            deck.0,
            projected,
            p.gen::<u64>(),
        )
    }
}
