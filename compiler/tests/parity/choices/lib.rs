#![no_std]
use soroban_sdk::{contract, contracterror, contractimpl, symbol_short, Env, Symbol};

const KEY: Symbol = symbol_short!("picked");

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Rejected {
    Missing = 5,
    Overflow = 6,
}

#[contract]
pub struct Choices;

fn missing() -> Rejected {
    Rejected::Missing
}

fn positive(v: &u32) -> bool {
    *v > 0
}

#[contractimpl]
impl Choices {
    fn increment(v: u32) -> Option<u32> {
        v.checked_add(1)
    }

    /// Evaluate all three policy checks, even on a declined request.
    pub fn policy(a: bool, b: bool) -> (bool, bool, bool, u32) {
        let mut checks = 0u32;
        let both = a & {
            checks += 1;
            b
        };
        let either = a | {
            checks += 1;
            b
        };
        let mut exactly_one = a;
        exactly_one ^= {
            checks += 1;
            b
        };
        (both, either, exactly_one, checks)
    }

    pub fn allowance(limit: Option<u32>, used: u32, active: bool) -> Option<u32> {
        limit
            .filter(positive)
            .filter(|&v| active && used <= v)
            .and_then(|v| v.checked_sub(used))
            .and_then(Self::increment)
            .map(|v: u32| -> u32 { v - 1 })
    }

    pub fn expires(expiry: Option<u32>, now: u32) -> (bool, bool, u32) {
        (
            expiry.is_some_and(|n| now >= n),
            expiry.is_none_or(|n| now < n),
            expiry.map_or_else(|| 0u32, |v| v.saturating_sub(now)),
        )
    }

    pub fn choose(a: Option<u32>, b: Option<u32>) -> (Option<u32>, Option<u32>, Option<u32>) {
        (a.or(b), a.and(b), a.xor(b))
    }

    pub fn both(a: Option<u32>, b: Option<u64>) -> (Option<u32>, Option<u64>) {
        a.zip(b).unzip()
    }

    pub fn defaulted(a: Option<u32>, flag: bool, base: u32) -> (u32, u32, u32) {
        let mut runs = 0u32;
        let b = a.or_else(|| {
            flag.then(|| {
                runs += 1;
                base
            })
        });
        let n = b.unwrap_or_else(|| {
            runs += 2;
            0u32
        });
        let m = flag
            .then_some({
                runs += 4;
                base
            })
            .map_or(
                {
                    runs += 8;
                    n
                },
                |v| v,
            );
        (n, m, runs)
    }

    pub fn observe(a: Option<u32>) -> (u32, bool, bool) {
        let mut seen = 0u32;
        let item = a
            .ok_or_else(missing)
            .inspect(|v: &u32| {
                seen = *v;
            })
            .inspect_err(|_| {
                seen = 1u32;
            });
        (
            seen,
            item.is_ok_and(|n| n > 0),
            item.is_err_and(|e| e == Rejected::Missing),
        )
    }

    pub fn fee(a: Option<u32>) -> Result<u32, Rejected> {
        a.ok_or_else(missing)
            .and_then(|n| n.checked_mul(2).ok_or(Rejected::Missing))
            .map_err(|_| Rejected::Overflow)
            .map(|n| n / 2)
    }

    pub fn recover(a: Option<u32>) -> u32 {
        a.ok_or(Rejected::Missing)
            .or_else(|reason| -> Result<u32, Rejected> {
                if reason == Rejected::Missing {
                    Ok(8u32)
                } else {
                    Err(reason)
                }
            })
            .map_or_else(|_| 0u32, |x| x.saturating_add(1))
    }

    pub fn demand(a: Option<u32>) -> u32 {
        a.expect("missing amount")
    }

    pub fn select(n: u32) -> (u32, u32) {
        let mut seen = 0u32;
        let picked = Some(n).map(|x| {
            for i in 0..4 {
                seen += 1;
                if i == x {
                    return i;
                }
            }
            5u32
        });
        (picked.unwrap(), seen)
    }

    pub fn try_next(n: u32, enabled: bool) -> u32 {
        let next = enabled.then_some(n).and_then(|n| -> Option<u32> {
            let v = n.checked_add(1)?;
            Some(v)
        });
        next.unwrap_or(77)
    }

    pub fn schedule(skip: u32, stop: u32) -> u32 {
        let mut seen = 0u32;
        'page: for page in 0..4 {
            for row in 0..3 {
                if page == skip {
                    continue 'page;
                }
                if page == stop && row == 1 {
                    break 'page;
                }
                seen += 1;
            }
        }
        seen
    }

    pub fn first(n: u32) -> u32 {
        let mut i = 0u32;
        loop {
            if n == i || i == 3 {
                break i;
            }
            i += 1;
        }
    }

    pub fn save(e: Env, n: u32, replace: bool) -> (u32, u32) {
        let stored: u32 = e.storage().instance().update(&KEY, |old: Option<u32>| {
            if replace {
                return n;
            }
            old.unwrap_or(n)
        });
        (stored, n)
    }
}
