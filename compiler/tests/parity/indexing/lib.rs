#![no_std]
extern crate alloc;
use alloc::collections::{BTreeMap, BTreeSet};
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Indexing;

#[contractimpl]
impl Indexing {
    pub fn settle(a: i32, b: i32, c: i32) -> (u32, u32, u32) {
        let mut amounts = BTreeMap::new();
        amounts.insert(a, 5u32);
        *amounts.entry(b).or_insert(0) += 7;
        amounts.entry(c).and_modify(|v| *v += 11).or_insert(11);
        let mut order = 0u32;
        for (&account, &units) in &amounts {
            order = order
                .wrapping_mul(31)
                .wrapping_add((account as u32) ^ units);
        }
        (order, amounts.len() as u32, amounts[&a])
    }

    pub fn limits(a: i32, b: i32, extra: i32) -> (i32, i32, u32, bool) {
        let mut slots = BTreeSet::from([a, b, -1, 0]);
        let new = slots.insert(extra);
        let count = slots.len() as u32;
        let first = slots.pop_first().unwrap();
        let last = slots.pop_last().unwrap();
        (first, last, count, new)
    }

    pub fn tiers(a: i32, b: i32, threshold: u32) -> u32 {
        let weights = BTreeMap::from([((a, threshold), 2u32), ((b, 1u32), 4), ((a, 0), 7)]);
        let mut trace = 0u32;
        for &power in weights.values() {
            trace = trace * 10 + power;
        }
        trace
    }

    pub fn lookup(a: i32, b: i32, key: i32) -> u32 {
        let mut quotas = BTreeMap::from([(a, 7u32), (b, 3)]);
        if let Some(v) = quotas.get_mut(&key) {
            *v += 1;
        }
        quotas[&key]
    }

    pub fn promote(a: i32, b: i32, target: i32) -> (i32, i32, Option<i32>, Option<i32>) {
        let mut queue = BTreeSet::new();
        queue.insert(a);
        let old = queue.replace(b);
        let selected = queue.get(&target).copied();
        (
            *queue.first().unwrap(),
            *queue.last().unwrap(),
            selected,
            old,
        )
    }

    pub fn cancel(a: i32, b: i32, target: i32) -> (bool, Option<i32>, bool, bool) {
        let mut queue = BTreeSet::from([a, b, 0]);
        let active = queue.contains(&target);
        let withdrawn = queue.take(&target);
        let sentinel = queue.remove(&0);
        queue.clear();
        (active, withdrawn, sentinel, queue.is_empty())
    }

    pub fn factions(a: i32, b: i32) -> (bool, bool, bool) {
        let voters = BTreeSet::from([a, 1]);
        let delegates = BTreeSet::from([b, 3]);
        let subset = voters.is_subset(&delegates);
        let superset = voters.is_superset(&delegates);
        let disjoint = voters.is_disjoint(&delegates);
        (subset, superset, disjoint)
    }

    pub fn reconcile(a: i32, b: i32) -> (u32, u32, u32, u32) {
        let current = BTreeSet::from([a, 1]);
        let next = BTreeSet::from([b, 3]);
        let mut members = 0u32;
        for &key in current.union(&next) {
            members = members.wrapping_mul(7).wrapping_add(key as u32);
        }
        let left = current.difference(&next).count();
        let both = current.intersection(&next).count();
        let churn = current.symmetric_difference(&next).count();
        (members, left as u32, both as u32, churn as u32)
    }

    pub fn partition(a: u32, b: u32, cut: u32) -> (u32, u32, u32) {
        let mut ids = BTreeSet::from([a, b, 4]);
        let mut upper = ids.split_off(&cut);
        upper.retain(|&key| key % 2 == 0);
        ids.append(&mut upper);
        let mut kept = 0u32;
        for &key in ids.iter() {
            kept = kept.wrapping_add(key);
        }
        let eligible = ids.range(cut..).count();
        (kept, eligible as u32, upper.len() as u32)
    }

    pub fn expire(a: u32, b: u32, cutoff: u32) -> (u32, u32, u32) {
        let mut ids = BTreeSet::from([a, b, 1]);
        let stale = ids
            .extract_if(..cutoff, |key| *key != 0)
            .collect::<BTreeSet<_>>();
        (
            stale.len() as u32,
            ids.len() as u32,
            stale.first().copied().unwrap_or(0),
        )
    }

    pub fn inspect(a: i32, b: i32, key: i32) -> (i32, i32, u32, bool, u32) {
        let fees = BTreeMap::from([(a, 30u32), (b, 40)]);
        let low = *fees.first_key_value().unwrap().0;
        let high = *fees.last_key_value().unwrap().0;
        let known = *fees.get_key_value(&a).unwrap().1;
        let assigned = fees.contains_key(&key);
        let fee = fees.get(&key).copied().unwrap_or(0);
        (low, high, known, assigned, fee)
    }

    pub fn release(a: u32, b: u32) -> (u32, u32, u32, u32, bool) {
        let mut tasks = BTreeMap::from([(1u32, a), (2, b), (3, 10)]);
        let previous = tasks.first_entry().unwrap().insert(7);
        *tasks.last_entry().unwrap().get_mut() += 5;
        let first = tasks.pop_first().unwrap().1;
        let last = tasks.pop_last().unwrap().1;
        let left = tasks.remove_entry(&2).unwrap().1;
        (previous, first, last, left, tasks.is_empty())
    }

    pub fn transfer(cut: u32, omit: u32) -> (u32, u32, u32, bool) {
        let mut slots = BTreeMap::from([(1u32, 5u32), (2, 8), (3, 11)]);
        let mut high = slots.split_off(&cut);
        high.retain(|&key, value| {
            *value += 1;
            key != omit
        });
        slots.append(&mut high);
        let removed = slots.remove(&omit).unwrap_or(0);
        let remaining = slots.len() as u32;
        let total = slots.into_values().sum::<u32>();
        high.clear();
        (removed, total, remaining, high.is_empty())
    }

    pub fn restock(cut: u32, bonus: u32) -> (u32, u32, u32) {
        let mut inventory = BTreeMap::from([(1u32, 5u32), (2, 8), (3, 11)]);
        for (&id, quantity) in inventory.iter_mut() {
            *quantity += id;
        }
        for (_, quantity) in inventory.range_mut(cut..) {
            *quantity = quantity.wrapping_add(bonus);
        }
        for quantity in inventory.values_mut() {
            *quantity = quantity.wrapping_mul(2);
        }
        let mut low = 0u32;
        for (_, &quantity) in inventory.range(..cut) {
            low = low.wrapping_add(quantity);
        }
        (low, inventory[&1], inventory[&3])
    }

    pub fn receipt(a: u32, b: u32, limit: u32) -> (u32, u32, u32, u32) {
        let mut fees = BTreeMap::from([(1u32, a), (2, b)]);
        let mut lines = alloc::vec::Vec::new();
        for (&id, &fee) in fees.iter() {
            lines.push(id.wrapping_add(fee));
        }
        let overdue = fees
            .extract_if(.., |_, amount| *amount > limit)
            .collect::<BTreeMap<_, _>>();
        let unpaid = overdue.keys().copied().sum::<u32>();
        let paid = fees.into_keys().sum::<u32>();
        (lines[0], lines[1], unpaid, paid)
    }
}
