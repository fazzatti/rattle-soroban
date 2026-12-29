#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype, Bytes, Env, Map, Vec};

#[contracttype]
#[derive(Clone)]
pub struct Batch {
    pub ids: Vec<u32>,
    pub flags: Bytes,
}

#[contract]
pub struct Removal;

#[contractimpl]
impl Removal {
    pub fn withdraw(items: Vec<u32>, index: u32) -> (Vec<u32>, bool, u32) {
        let mut remaining = items;
        let taken = remaining.remove(index);
        let count = remaining.len();
        (remaining, taken.is_some(), count)
    }

    pub fn clear(items: Map<u32, i32>, id: u32) -> (Map<u32, i32>, Option<u32>) {
        let mut remaining = items;
        let cleared = remaining.remove(id);
        let count = remaining.len();
        (remaining, cleared.map(|_| count))
    }

    pub fn shift(items: Bytes, index: u32) -> (Bytes, bool, u32) {
        let mut remaining = items;
        let removed = remaining.remove(index);
        let n = remaining.len();
        (remaining, removed.is_none(), n)
    }

    pub fn erase(e: Env, id: u32, index: u32) -> (Batch, bool, bool) {
        let mut batch = Batch {
            ids: Vec::from_array(&e, [id, 9u32]),
            flags: Bytes::from_slice(&e, &[1, 2, 3]),
        };
        let changed = batch.ids.remove(index);
        let flag = batch.flags.remove(index);
        (batch, changed.is_some(), flag.is_some())
    }

    pub fn prices(e: Env, id: u32, cost: i32) -> Map<u32, i32> {
        let pairs = [(id, 1i32), (3u32, 2i32), (id, cost)];
        let mut prices = Map::from_array(&e, pairs);
        prices.set(4u32, 9);
        prices
    }
}
