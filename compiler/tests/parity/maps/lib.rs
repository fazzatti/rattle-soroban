#![no_std]
use soroban_sdk::{contract, contractimpl, Env, Map, Val, Vec};

#[contract]
pub struct Dictionary;

#[contractimpl]
impl Dictionary {
    pub fn construct(e: Env, n: i32) -> (Map<u32, i32>, Vec<u32>, Vec<i32>) {
        let mut m = Map::from_array::<3>(&e, [(4u32, 1i32), (2u32, n), (4u32, n)]);
        m.set(3, -2);
        (m.clone(), m.keys(), m.values())
    }

    pub fn lookup(m: Map<u32, i32>, k: u32) -> (bool, u32, bool, Option<i32>) {
        (m.is_empty(), m.len(), m.contains_key(k), m.get(k))
    }

    pub fn indexing(m: Map<u32, i32>, k: u32) -> i32 {
        m.get_unchecked(k)
    }

    pub fn take(m: Map<u32, i32>, k: u32) -> (bool, Map<u32, i32>) {
        let mut v = m;
        let had = v.remove(k).is_some();
        (had, v)
    }

    pub fn erase(m: Map<u32, i32>, k: u32) -> Map<u32, i32> {
        let mut v = m;
        v.remove_unchecked(k);
        v
    }

    pub fn transform(m: Map<u32, i32>) -> Map<i32, u32> {
        assert!(m.len() <= 4);
        let mut out: Map<i32, u32> = Map::new(m.env());
        for (k, v) in m.iter() {
            out.set(v, k);
        }
        out
    }

    pub fn views(m: Map<u32, i32>) -> (Val, Val) {
        (*m.as_val(), m.to_val())
    }
}
