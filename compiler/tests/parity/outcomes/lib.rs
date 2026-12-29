#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Outcomes;

#[contractimpl]
impl Outcomes {
    pub fn reserve(
        current: Option<u32>,
        limit: u32,
        release: bool,
    ) -> (Option<u32>, Option<u32>, u32) {
        let mut value = current;
        let mut visits = 0u32;
        let taken = value.take_if(|amount| {
            visits += 1;
            *amount = amount.saturating_add(1);
            release && *amount <= limit
        });
        (taken, value, visits)
    }

    pub fn insert(current: Option<u32>, amount: u32) -> (u32, u32, u32, Option<u32>, u32) {
        let mut value = current;
        let mut runs = 0u32;
        let entry = value.get_or_insert_with(|| {
            runs += 1;
            amount
        });
        *entry = entry.saturating_add(2);
        let after = *entry;
        let _ = value.get_or_insert({
            runs += 2;
            0u32
        });
        let old = value.replace(amount);
        let out = value.take();
        *value.get_or_insert_default() += 1;
        let base = value.unwrap();
        let last = *value.insert(amount);
        (after, old.unwrap(), runs, out, last.saturating_add(base))
    }

    pub fn view(current: Option<u32>) -> (u32, u32, u32, u32, u32) {
        let mut value = current;
        let mut seen = 0u32;
        let x = value.as_ref().copied().inspect(|v| {
            seen = *v;
        });
        let y = value.as_ref().cloned();
        let p = value.as_ref().as_deref().copied().unwrap_or_default();
        if value.is_some() {
            *value.as_mut().as_deref_mut().unwrap() = p;
        }
        let add = value.iter().copied().sum::<u32>();
        value.iter_mut().for_each(|v| *v = v.saturating_add(1));
        (
            seen,
            x.unwrap_or_default(),
            y.unwrap_or_default(),
            add,
            value.unwrap_or_default(),
        )
    }

    pub fn pinned(current: Option<u32>) -> (u32, u32, u32) {
        let mut value = current;
        if value.is_none() {
            return (0u32, 0u32, 0u32);
        }
        let old = *core::pin::Pin::new(&value).as_pin_ref().unwrap();
        *core::pin::Pin::new(&mut value).as_pin_mut().unwrap() = old.saturating_add(1);
        value
            .as_mut_slice()
            .iter_mut()
            .for_each(|v| *v = v.saturating_add(1));
        (old, value.unwrap(), value.as_slice().len() as u32)
    }

    pub fn nested(current: Option<u32>, valid: bool, accepted: bool) -> (Option<u32>, u32, u32) {
        let enabled = valid.then_some(current).flatten();
        let status: Result<Option<u32>, u32> = if valid { Ok(current) } else { Err(7) };
        let amount = status
            .transpose()
            .transpose()
            .unwrap_or(Some(9))
            .unwrap_or_default();
        let nested: Result<Result<u32, u32>, u32> = if valid {
            Ok(accepted.then(|| amount.saturating_add(1)).ok_or(12))
        } else {
            Err(13)
        };
        (enabled, amount, nested.flatten().unwrap_or_else(|n| n))
    }

    pub fn reconcile(
        current: Option<u32>,
        replacement: Option<u32>,
    ) -> (u32, u32, Option<u32>, Option<u32>, u32) {
        let first = current.ok_or(3u32);
        let second = replacement.ok_or(4u32);
        let found = first.is_ok();
        let selected = if found {
            first.expect("amount")
        } else {
            first.expect_err("missing")
        };
        (
            first.and(second).unwrap_or_default(),
            first.or(second).map_or(0, |v| v),
            first.ok(),
            second.err(),
            selected,
        )
    }

    pub fn receipt(current: Option<u32>) -> (u32, u32, u32, u32, u32) {
        let mut status = current.ok_or(5u32);
        let prior = status.as_ref().copied().unwrap_or_default();
        let copy = status.as_ref().cloned().unwrap_or_default();
        let initial = status.as_ref().as_deref().copied().unwrap_or_default();
        let failed = status.is_err();
        if failed {
            *status.as_mut().unwrap_err() += 1;
            return (prior, copy, initial, 0, status.unwrap_err());
        }
        *status.as_mut().as_deref_mut().unwrap() = initial.saturating_add(1);
        let total = status.iter().copied().sum::<u32>();
        status.iter_mut().for_each(|v| *v = v.saturating_add(1));
        (prior, copy, initial, total, status.unwrap())
    }

    pub fn reorder(a: u32, b: u32) -> (u32, u32, u32, u32) {
        let mut left = a;
        let mut right = b;
        let v = &mut left;
        core::mem::swap(v, &mut right);
        let old = core::mem::replace(v, 7);
        let other = core::mem::take(&mut right);
        (old, other, right, left)
    }

    pub fn stop(a: u32, b: u32, c: u32) -> (Option<u32>, Option<u32>, u32, u32, u32) {
        let mut xs = [a, b, c];
        let y = xs
            .iter_mut()
            .filter_map(|x| {
                *x = x.saturating_add(1);
                (*x == 3).then_some(*x)
            })
            .next();
        let z = xs.iter_mut().rev().find_map(|x| {
            *x = x.saturating_add(2);
            (*x != u32::MAX).then_some(*x)
        });
        (y, z, xs[0], xs[1], xs[2])
    }

    pub fn release(current: Option<u32>, add: u32) -> Option<u32> {
        let mut amount = current;
        if let Some(ref mut value) = amount {
            *value = value.saturating_add(add);
        }
        let Some(entry) = amount.as_mut() else {
            return current;
        };
        let saved = core::mem::take(entry);
        Option::<u32>::Some(saved)
    }

    pub fn redeem(current: Option<u32>, fee: u32) -> (bool, u32) {
        let mut available = if let Some(&n) = current.as_ref() {
            Result::<u32, u32>::Ok(n)
        } else {
            Err::<u32, u32>(fee)
        };
        match &mut available {
            Ok(n) if *n >= fee => *n -= fee,
            Ok(n) => *n = 0,
            Err(cost) => *cost = cost.saturating_add(1),
        }
        match &available {
            Result::Ok(n) => (true, *n),
            Result::Err(n) => (false, *n),
        }
    }
}
