use super::Pair;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn duplicate_accounts_and_signed_order_match_rust() {
    let p = Pair::new("indexing");
    for (a, b, c) in [
        (3i32, -1, 4),
        (0, 0, -1),
        (-1, 3, -1),
        (7, 7, 7),
        (i32::MAX, 0, i32::MIN),
        (i32::MIN, i32::MAX, i32::MAX),
    ] {
        let mut totals = BTreeMap::<i32, u32>::new();
        for (account, amount) in [(a, 5), (b, 7), (c, 11)] {
            *totals.entry(account).or_default() += amount;
        }
        let order = totals.iter().fold(0u32, |acc, (&k, &v)| {
            acc.wrapping_mul(31).wrapping_add((k as u32) ^ v)
        });
        p.returns(
            "settle",
            (a, b, c),
            (order, totals.len() as u32, totals[&a]),
        );

        let mut keys = BTreeSet::from([a, b, -1, 0]);
        let fresh = keys.insert(c);
        p.returns(
            "limits",
            (a, b, c),
            (
                *keys.first().unwrap(),
                *keys.last().unwrap(),
                keys.len() as u32,
                fresh,
            ),
        );
    }
}

#[test]
fn compound_keys_use_lexicographic_order_and_lookup_checks_presence() {
    let p = Pair::new("indexing");
    for (a, b) in [(0i32, 0), (7, 7), (-1, 4), (3, -3), (i32::MAX, i32::MIN)] {
        for threshold in [0u32, 1, 2, u32::MAX] {
            let weights = BTreeMap::from([((a, threshold), 2u32), ((b, 1), 4), ((a, 0), 7)]);
            let order = weights
                .into_values()
                .fold(0u32, |acc, power| acc * 10 + power);
            p.returns("tiers", (a, b, threshold), order);
        }
        for key in [a, b, 2] {
            if key == b {
                p.returns("lookup", (a, b, key), 4u32);
            } else if key == a {
                p.returns("lookup", (a, b, key), 8u32);
            } else {
                p.rejects("lookup", (a, b, key));
            }
        }
    }
}

#[test]
fn membership_operations_preserve_sorted_unique_order_and_overlap() {
    let p = Pair::new("indexing");
    for (a, b, target) in [
        (3i32, 1, 3),
        (0, 0, 0),
        (1, 3, 1),
        (-1, 4, 0),
        (2, 2, 1),
        (i32::MIN, i32::MAX, -1),
    ] {
        let selected = (target == a || target == b).then_some(target);
        p.returns(
            "promote",
            (a, b, target),
            (a.min(b), a.max(b), selected, (a == b).then_some(a)),
        );
        let known = target == 0 || selected.is_some();
        p.returns(
            "cancel",
            (a, b, target),
            (known, known.then_some(target), target != 0, true),
        );
        let current = BTreeSet::from([a, 1]);
        let next = BTreeSet::from([b, 3]);
        p.returns(
            "factions",
            (a, b),
            (
                current.is_subset(&next),
                next.is_subset(&current),
                current.is_disjoint(&next),
            ),
        );
        let mut all = vec![a, 1, b, 3];
        all.sort_unstable();
        all.dedup();
        let fingerprint = all
            .iter()
            .fold(0u32, |acc, &v| acc.wrapping_mul(7).wrapping_add(v as u32));
        let shared = (current.len() + next.len() - all.len()) as u32;
        p.returns(
            "reconcile",
            (a, b),
            (
                fingerprint,
                current.len() as u32 - shared,
                shared,
                all.len() as u32 - shared,
            ),
        );
        let known = if a == b { 40u32 } else { 30u32 };
        let fee = if target == b {
            40u32
        } else if target == a {
            30
        } else {
            0
        };
        p.returns(
            "inspect",
            (a, b, target),
            (a.min(b), a.max(b), known, fee != 0, fee),
        );
    }
}

#[test]
fn partition_and_expiry_handle_empty_halves_equal_ids_and_endpoint_values() {
    let p = Pair::new("indexing");
    for (a, b, cut) in [
        (1u32, 2, 0),
        (3, 4, 3),
        (0, 0, 1),
        (7, 7, 9),
        (u32::MAX, 2, 3),
        (0, u32::MAX, u32::MAX),
    ] {
        let ids = BTreeSet::from([a, b, 4]);
        let kept = ids
            .iter()
            .filter(|&&n| n < cut || n % 2 == 0)
            .fold(0u32, |sum, &n| sum.wrapping_add(n));
        let eligible = ids.iter().filter(|&&n| n >= cut && n % 2 == 0).count() as u32;
        p.returns("partition", (a, b, cut), (kept, eligible, 0u32));
        let all = BTreeSet::from([a, b, 1]);
        let stale: Vec<_> = all.iter().copied().filter(|&n| n != 0 && n < cut).collect();
        p.returns(
            "expire",
            (a, b, cut),
            (
                stale.len() as u32,
                (all.len() - stale.len()) as u32,
                stale.first().copied().unwrap_or(0),
            ),
        );
        p.returns("release", (a, b), (a, 7u32, 15u32, b, true));
        let unpaid = u32::from(a > cut) + 2 * u32::from(b > cut);
        p.returns(
            "receipt",
            (a, b, cut),
            (a.wrapping_add(1), b.wrapping_add(2), unpaid, 3 - unpaid),
        );
    }
}

#[test]
fn transfers_apply_only_to_the_requested_key_range() {
    let p = Pair::new("indexing");
    for cut in [0u32, 1, 2, 3, 4, u32::MAX] {
        let stock = [(1u32, 5u32), (2, 8), (3, 11)];
        for omit in [0u32, 1, 2, 3, 4] {
            let mut removed = 0u32;
            let mut total = 0u32;
            let mut remaining = 0u32;
            for (key, v) in stock {
                if key != omit {
                    total += v + u32::from(key >= cut);
                    remaining += 1;
                } else if key < cut {
                    removed = v;
                }
            }
            p.returns("transfer", (cut, omit), (removed, total, remaining, true));
        }
        for bonus in [0u32, 1, 10, u32::MAX] {
            let amounts = stock.map(|(key, v)| {
                let extra = if key >= cut { bonus } else { 0 };
                (key, (key + v).wrapping_add(extra).wrapping_mul(2))
            });
            let low = amounts
                .iter()
                .filter(|(key, _)| *key < cut)
                .map(|&(_, v)| v)
                .sum::<u32>();
            p.returns("restock", (cut, bonus), (low, amounts[0].1, amounts[2].1));
        }
    }
}
