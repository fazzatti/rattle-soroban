#![no_std]
use core::ops::Bound::Excluded;
use soroban_sdk::ledger::Ledger;
use soroban_sdk::prng::{Fill, Gen, GenRange, Prng};
use soroban_sdk::storage::{Persistent, Storage};
use soroban_sdk::{contract, contractimpl, Bytes, BytesN, Env, Vec};

#[contract]
pub struct Samples;

#[contractimpl]
impl Samples {
    pub fn stream(e: Env, seed: BytesN<32>, n: u32) -> (u64, Bytes, BytesN<8>, u32) {
        let rng = e.prng();
        rng.seed(seed.into_bytes());
        let sample: u64 = rng.gen();
        let bytes: Bytes = rng.gen_len(n);
        let fixed = rng.gen::<BytesN<8>>();
        (sample, bytes, fixed, rng.env().ledger().sequence())
    }

    pub fn range(e: Env, lo: u64, hi: u64) -> u64 {
        e.prng().gen_range(lo..=hi)
    }

    pub fn half_open(e: Env, end: u64) -> u64 {
        e.prng().gen_range::<u64>(..end)
    }

    pub fn tail(e: Env, start: u64) -> u64 {
        e.prng().gen_range(start..)
    }

    pub fn replace(e: Env, a: Bytes, b: BytesN<8>) -> (Bytes, BytesN<8>, u64) {
        let mut x = a;
        let mut y = b;
        let mut z = 0u64;
        e.prng().fill(&mut x);
        e.prng().fill(&mut y);
        e.prng().fill(&mut z);
        (x, y, z)
    }

    pub fn permute(e: Env, v: Vec<u32>) -> (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>) {
        let mut a = v.clone();
        let mut b = v.clone();
        e.prng().shuffle(&mut a);
        b.shuffle();
        (a, b, v.to_shuffled(), v)
    }

    pub fn batches(e: Env, seed: BytesN<32>) -> (BytesN<6>, BytesN<4>, u64) {
        let rng = e.prng();
        rng.seed(seed.into_bytes());
        let first: [u8; 6] = Gen::gen(&rng);
        let mut ticket = [0u8; 4];
        Fill::fill(&mut ticket, &rng);
        (
            BytesN::from_array(&e, &first),
            BytesN::from_array(&e, &ticket),
            rng.gen(),
        )
    }

    pub fn window(e: Env, seed: BytesN<32>, start: u32, end: u32) -> (BytesN<8>, u64) {
        let rng = e.prng();
        rng.seed(seed.into_bytes());
        let mut frame = [165u8; 8];
        rng.fill(&mut frame[start as usize..end as usize]);
        (BytesN::from_array(&e, &frame), rng.gen())
    }

    pub fn ticket(e: Env, key: u32, lo: u64, hi: u64) -> (u64, u32) {
        let rng: Prng = Env::prng(&e);
        let clock: Ledger = e.ledger();
        let store: Storage = Env::storage(&e);
        let tickets: &Persistent = &Storage::persistent(&store);
        let draw = <u64 as GenRange>::gen_range(&rng, (Excluded(lo), Excluded(hi)));
        Persistent::set(tickets, &key, &draw);
        (draw, Ledger::sequence(&clock))
    }
}
