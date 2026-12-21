#![no_std]
use soroban_sdk::{contract, contractimpl, Map, Vec};

#[contract]
pub struct Fallible;

#[contractimpl]
impl Fallible {
    pub fn checked(v: Vec<u32>, i: u32) -> (bool, Option<u32>, bool, bool) {
        let item = v.try_get(i);
        (
            item.is_ok(),
            item.unwrap_or(Some(99)),
            v.try_first().is_err(),
            v.try_last().is_err(),
        )
    }

    pub fn unchecked(v: Vec<u32>, i: u32) -> (u32, u32, u32) {
        (
            v.try_first_unchecked().unwrap_or(51),
            v.try_get_unchecked(i).unwrap_or(52),
            v.try_last_unchecked().unwrap_or(53),
        )
    }

    pub fn pop(v: Vec<u32>) -> (Option<u32>, Option<u32>, Vec<u32>) {
        let mut a = v;
        let first = a.try_pop_front().unwrap_or(Some(77));
        let last = a.try_pop_back().unwrap_or(Some(88));
        (first, last, a)
    }

    pub fn take(v: Vec<u32>) -> (u32, u32, Vec<u32>) {
        let mut a = v;
        let last = a.try_pop_back_unchecked().unwrap_or(80);
        let first = a.try_pop_front_unchecked().unwrap_or(70);
        (last, first, a)
    }

    pub fn lookup(m: Map<u32, u32>, key: u32) -> (bool, Option<u32>) {
        let item = m.try_get(key);
        (item.is_err(), item.unwrap_or(Some(77)))
    }

    pub fn at(m: Map<u32, u32>, key: u32) -> u32 {
        match m.try_get_unchecked(key) {
            Ok(value) => value,
            Err(_) => 91,
        }
    }

    pub fn count(v: Vec<u32>) -> (u32, u32) {
        assert!(v.len() <= 4);
        let mut good = 0u32;
        let mut bad = 0u32;
        for item in v.try_iter() {
            if item.is_ok() {
                good += 1;
            }
        }
        for item in v.into_try_iter() {
            if item.is_err() {
                bad += 1;
            }
        }
        (good, bad)
    }

    pub fn entries(m: Map<u32, u32>) -> (u32, u32) {
        assert!(m.len() <= 4);
        let mut good = 0u32;
        let mut bad = 0u32;
        for item in m.try_iter() {
            if item.is_ok() {
                good += 1;
            }
        }
        for item in m.into_try_iter() {
            if item.is_err() {
                bad += 1;
            }
        }
        (good, bad)
    }

    pub fn locate(v: Vec<u32>, key: u32) -> (bool, u32) {
        let found = v.binary_search(key);
        match found {
            Ok(i) => (true, i),
            Err(i) => (false, i),
        }
    }

    pub fn accepted(m: Map<u32, u32>) -> u32 {
        assert!(m.len() <= 4);
        let mut total = 0u32;
        for item in m.try_iter() {
            if item.is_ok() {
                let (k, v) = item.unwrap();
                total = total.wrapping_add(k).wrapping_add(v);
            }
        }
        total
    }

    pub fn parse(v: Vec<u32>) -> u32 {
        assert!(v.len() <= 4);
        let mut total = 0u32;
        for item in v.try_iter() {
            let found = match item {
                Ok(value) => value,
                Err(_) => 0,
            };
            total = total.wrapping_add(found);
        }
        total
    }

    pub fn insertion(v: Vec<u32>, key: u32) -> u32 {
        v.binary_search(key).unwrap_err()
    }

    pub fn first(v: Vec<u32>) -> Option<u32> {
        v.try_first().unwrap()
    }
}
