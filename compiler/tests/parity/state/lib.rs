#![no_std]
use soroban_sdk::{
    contract, contracterror, contractimpl, symbol_short, Bytes, Env, String, Symbol, Val,
};

const KEY: Symbol = symbol_short!("SCORE");
const FLAG: Symbol = symbol_short!("FLAG");

#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum Error {
    Paused = 4,
}

#[contract]
pub struct Scores;

fn next_score(old: Option<u32>) -> u32 {
    old.unwrap_or(0) + 1
}

fn create_score(old: Option<u32>) -> Result<u32, Error> {
    if old.is_some() {
        Err(Error::Paused)
    } else {
        Ok(7)
    }
}

fn default_marker(old: Option<Val>) -> Val {
    old.unwrap_or(Val::from_u32(7).to_val())
}

#[contractimpl]
impl Scores {
    pub fn ambient(e: Env, n: u32) -> (u32, u32, u32) {
        let guest = Env::default();
        guest.storage().instance().set(&KEY, &n);
        let seen: u32 = e.storage().instance().get(&KEY).unwrap();
        e.storage().instance().set(&KEY, &(seen + 1));
        let read = || guest.storage().instance().get::<_, u32>(&KEY).unwrap();
        (seen, read(), Env::default().ledger().sequence())
    }

    pub fn ambient_read() -> u32 {
        let guest: Env = Default::default();
        guest.storage().instance().get::<_, u32>(&KEY).unwrap_or(0)
    }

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

    pub fn advance(e: Env, step: u32) -> (u32, u32, u32, u32) {
        let s = e.storage();
        let mut calls = 0u32;
        let mut add = |old: Option<u32>| {
            calls += 1;
            old.unwrap_or(0) + step + calls
        };
        let instance = s.instance().update(&KEY, next_score);
        let persistent = s.persistent().update(&KEY, &mut add);
        let temporary = s.temporary().update(&KEY, add);
        (instance, persistent, temporary, calls)
    }

    pub fn guarded(e: Env, accept: bool) -> (bool, bool, u32) {
        let s = e.storage();
        let mut calls = 0u32;
        let save = |old: Option<u32>| -> Result<u32, Error> {
            calls += 1;
            let previous = old.unwrap_or(0);
            s.instance().set(&KEY, &(previous + calls));
            if !accept {
                return Err(Error::Paused);
            }
            Ok(previous + 4)
        };
        let created = s.persistent().try_update(&KEY, create_score).is_ok();
        let applied = s.temporary().try_update(&KEY, save).is_ok();
        (created, applied, calls)
    }

    pub fn marker(e: Env, save: bool) -> (Val, Val) {
        let s = e.storage().temporary();
        if save {
            s.set(&17u32, &Val::from_void().to_val());
        } else {
            s.remove(&17u32);
        }
        let value = s.update(&17u32, default_marker);
        (value, s.get::<_, Val>(&17u32).unwrap())
    }

    pub fn flagged(e: Env, seed: u32) -> (bool, bool, bool, bool) {
        let s = e.storage().temporary();
        if seed == 0 {
            s.remove(&FLAG);
        } else if seed == 1 {
            s.set(&FLAG, &Some(Val::from_void().to_val()));
        } else {
            s.set(&FLAG, &Some(Val::from_u32(seed).to_val()));
        }
        let saved = s.update::<_, Option<Val>>(&FLAG, |old| match old {
            None => Some(Val::from_void().to_val()),
            Some(None) => None,
            Some(Some(_)) => Some(Val::from_u32(7).to_val()),
        });
        let stored: Option<Option<Val>> = s.get(&FLAG);
        let changed = s.try_update::<_, _, Error>(&FLAG, |old: Option<Option<Val>>| {
            if old.is_some_and(|v| v.is_none()) {
                Ok(Some(Val::from_void().to_val()))
            } else {
                Err(Error::Paused)
            }
        });
        (
            saved.is_some(),
            stored.is_some(),
            stored.unwrap().is_none(),
            changed.is_ok_and(|v| v.is_some()),
        )
    }

    pub fn composite(e: Env, accept: bool) -> (bool, u32, u32) {
        let s = e.storage().temporary();
        let mut calls = 0u32;
        let changed = s.try_update::<_, u32, _>(
            &(
                {
                    calls += 1;
                    KEY
                },
                "Code",
                [1u8, 2],
            ),
            |old| -> Result<u32, Error> {
                calls += 1;
                if accept {
                    Ok(old.unwrap_or(0) + 1)
                } else {
                    Err(Error::Paused)
                }
            },
        );
        let name = "Code";
        let wire = (
            KEY,
            String::from_str(&e, name),
            Bytes::from_array(&e, &[1u8, 2]),
        );
        (changed.is_ok(), s.get::<_, u32>(&wire).unwrap_or(0), calls)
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
