#![no_std]
use soroban_sdk::{contract, contractimpl, vec, BytesN, Env, IntoVal, Map, TryFromVal, Val, Vec};

#[contract]
pub struct Generic;

type Pair<L, R> = (L, R);
type Block<const N: usize> = BytesN<N>;

fn keep<T>(value: T) -> T {
    value
}

fn choose<T>(enabled: bool, yes: T, no: T) -> T {
    if enabled {
        yes
    } else {
        no
    }
}

fn copy_value<T: Copy>(n: &T) -> T {
    *n
}

fn add<T: core::ops::Add<Output = T>>(left: T, right: T) -> T {
    left + right
}

fn cap<const MAX: u32>(n: u32) -> u32 {
    n.min(MAX)
}

fn width<const N: usize>(_bytes: BytesN<N>) -> u32 {
    N as u32
}

fn pack<T>(e: &Env, item: T) -> Vec<T>
where
    T: Clone + IntoVal<Env, Val> + TryFromVal<Env, Val>,
{
    vec![e, item]
}

fn empty<K, V>(m: Map<K, V>) -> bool
where
    K: Clone + IntoVal<Env, Val> + TryFromVal<Env, Val>,
    V: Clone + IntoVal<Env, Val> + TryFromVal<Env, Val>,
{
    m.is_empty()
}

#[contractimpl]
impl Generic {
    fn low<T: Ord>(left: T, right: T) -> T {
        left.min(right)
    }

    pub fn bounds(n: u32, flag: bool, delta: i64) -> Pair<u32, i64> {
        let x = Self::low(cap::<100>(n), 100u32);
        let y = choose::<i64>(flag, copy_value(&delta), 0);
        (choose(flag, x, 7u32), y)
    }

    pub fn total(a: u32, b: u32) -> u32 {
        add(a, b)
    }

    pub fn sizes(small: Block<8>, big: Block<32>) -> Pair<u32, u32> {
        (width(small), width::<32>(big))
    }

    pub fn singleton(e: Env, n: Option<u32>) -> Vec<u32> {
        pack(&e, n.map(keep).unwrap_or(0u32))
    }

    pub fn vacant(rows: Map<u32, u64>) -> bool {
        empty(rows)
    }
}
