#![no_std]
use soroban_sdk::{contract, contracterror, contractimpl, symbol_short, Env, Symbol};

const KEY: Symbol = symbol_short!("SCORE");

#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum Error {
    Paused = 4,
}

#[contract]
pub struct Scores;

#[contractimpl]
impl Scores {
    pub fn store(e: Env, n: u32) {
        let s = e.storage();
        s.instance().set(&KEY, &n);
        s.persistent().set(&KEY, &(n + 1));
        s.temporary().set(&KEY, &(n + 2));
    }

    pub fn cached(e: Env, fallback: u32) -> u32 {
        if let Some(score) = e.storage().persistent().get::<_, u32>(&KEY) {
            score
        } else {
            fallback
        }
    }

    pub fn present(e: Env) -> (bool, bool, bool) {
        let s = e.storage();
        (
            s.instance().has(&KEY),
            s.persistent().has(&KEY),
            s.temporary().has(&KEY),
        )
    }

    pub fn values(e: Env) -> (Option<u32>, Option<u32>, Option<u32>) {
        let s = e.storage();
        (
            s.instance().get(&KEY),
            s.persistent().get(&KEY),
            s.temporary().get(&KEY),
        )
    }

    pub fn clear(e: Env) {
        let s = e.storage();
        s.temporary().remove(&KEY);
        s.persistent().remove(&KEY);
        s.instance().remove(&KEY);
    }

    pub fn bump(e: Env) -> (u32, u32, u32) {
        let s = e.storage();
        (
            s.instance()
                .update(&KEY, |v: Option<u32>| v.unwrap_or(0) + 1),
            s.persistent()
                .update(&KEY, |v: Option<u32>| v.unwrap_or(0) + 2),
            s.temporary()
                .update(&KEY, |v: Option<u32>| v.unwrap_or(0) + 3),
        )
    }

    pub fn attempt(e: Env, yes: bool) -> Result<u32, Error> {
        let s = e.storage();
        s.instance().try_update::<_, u32, Error>(&KEY, |_| Ok(11))?;
        s.persistent()
            .try_update::<_, u32, Error>(&KEY, |_| Ok(13))?;
        s.temporary().try_update::<_, u32, Error>(&KEY, |_| {
            if yes {
                Ok(15)
            } else {
                Err(Error::Paused)
            }
        })
    }

    pub fn keep(e: Env) {
        let s = e.storage();
        s.instance().extend_ttl(20_000, 40_000);
        s.persistent().extend_ttl(&KEY, 20_000, 40_000);
        s.temporary().extend_ttl(&KEY, 1000, 5000);
    }

    pub fn bounded(e: Env) {
        let s = e.storage();
        s.instance().extend_ttl_with_limits(60_000, 100, 40_000);
        s.persistent()
            .extend_ttl_with_limits(&KEY, 60_000, 100, 40_000);
    }

    pub fn max_ttl(e: Env) -> u32 {
        e.storage().max_ttl()
    }

    pub fn alias(e: Env, key: Symbol, n: u32) -> Option<u32> {
        let s = e.storage().persistent();
        s.set(&key, &n);
        s.get(&KEY)
    }
}
