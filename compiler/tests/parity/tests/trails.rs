use super::Pair;
use soroban_sdk::{testutils::Address as _, Address};

fn rows() -> [[u32; 3]; 8] {
    [
        [0, 0, 0],
        [1, 2, 3],
        [8, 5, 2],
        [7, 4, 10],
        [u32::MAX, 0, 1],
        [1, u32::MAX, 1],
        [2, 1, 2],
        [9, 6, 11],
    ]
}

#[test]
fn ties_sorted_prefixes_and_stateful_projections() {
    let pair = Pair::new("trails");
    for row @ [a, b, c] in rows() {
        let lo = row.into_iter().min_by_key(|v| v % 3).unwrap();
        let hi = row.into_iter().max_by_key(|v| v % 3).unwrap();
        let first = row.into_iter().min_by_key(|v| v % 2).unwrap();
        let last = row.into_iter().max_by_key(|v| v % 2).unwrap();
        pair.returns("awards", (a, b, c), (lo, hi, first, last, 3u32));
        let keys = row.map(|x| x % 3);
        let visits = if keys[0] > keys[1] { 2u32 } else { 3 };
        pair.returns(
            "order",
            (a, b, c),
            (row.is_sorted(), a > b && b > c, keys.is_sorted(), visits),
        );
        pair.returns("queue", (a, b, c), (a, a, b, c, 3u32));
        let even = row.into_iter().filter(|v| v % 2 == 0).count() as u32;
        pair.returns("channels", (a, b, c), (even, 3 - even, b, c));
        let add = a
            .checked_add(1)
            .unwrap_or(0)
            .wrapping_add(b.checked_add(1).unwrap_or(0));
        pair.returns("expand", (a, b), (1 ^ b, add));
    }
}

#[test]
fn search_and_short_circuit_residuals_from_both_ends() {
    let pair = Pair::new("trails");
    for row @ [a, b, c] in rows() {
        for n in [0u32, 1, 2, 3, 9, u32::MAX] {
            let pos = row.iter().rposition(|&x| x >= n).map(|x| x as u32);
            let found = row.into_iter().rfind(|&x| x < n);
            let target = row.iter().nth_back(n as usize).copied();
            let fwd = row.get(n as usize).copied();
            let end = c ^ n;
            pair.returns(
                "back",
                (a, b, c, n),
                (pos, found, target, fwd.unwrap_or(0) ^ end),
            );
            let (mut visits, mut last) = (0u32, 0u32);
            for x in row {
                visits += 1;
                let y = last.saturating_add(x);
                if y > n {
                    break;
                }
                last = y;
            }
            let mut max = 0u32;
            for v in row.into_iter().skip_while(|v| *v == 0) {
                if v > n || v == u32::MAX {
                    break;
                }
                max = max.max(v + 1);
            }
            pair.returns("cutoff", (a, b, c, n), (last, visits, max));
            let sum = a.checked_add(b).and_then(|x| x.checked_add(c));
            let left = sum.and_then(|x| n.checked_sub(x));
            let prod = row.map(|x| x % 7).into_iter().product::<u32>();
            pair.returns(
                "budget",
                (a, b, c, n),
                (sum, left, row.iter().all(|&v| v <= n), prod),
            );
        }
    }
}

#[test]
fn comparison_stops_on_a_mismatch_or_a_shorter_sequence() {
    let pair = Pair::new("trails");
    for [a, b, n] in rows() {
        pair.returns("relation", (a, b, n), (b < n, b > n, b <= n, b >= n));
        pair.returns(
            "prefix",
            (a, b, n),
            (b == n, b != n, n < 2 || b < n, n < 2 || b > n),
        );
    }
}

#[test]
fn cycle_clones_the_source_and_does_not_force_a_fifth_item() {
    let pair = Pair::new("trails");
    let (x, y) = (Address::generate(pair.env()), Address::generate(pair.env()));
    for n in [0u32, 1, 2, 3, 4, u32::MAX] {
        let candidate = [x.clone(), y.clone(), x.clone(), y.clone()]
            .get(n as usize)
            .cloned();
        pair.returns("owners", (&x, &y, n), candidate);
    }
}

#[test]
fn lengths_are_guest_usize_even_for_signed_ranges() {
    let pair = Pair::new("trails");
    for (a, b) in [(i32::MIN, i32::MAX), (-3, 6), (0, 0), (5, 4), (0, 1)] {
        for step in [0u32, 1, 2, 5, u32::MAX] {
            if step == 0 {
                pair.rejects("counts", (a, b, step));
            } else {
                let len = (a..b).len() as u32;
                let k = len.saturating_sub(1).div_ceil(step);
                pair.returns("counts", (a, b, step), (k, k, len));
            }
        }
    }
}

#[test]
fn wide_range_cardinalities_saturate_only_the_lower_bound() {
    let pair = Pair::new("trails");
    for (start, end) in [
        (0u64, 0u64),
        (7, 4),
        (0, u32::MAX as u64),
        (1, 1u64 << 32),
        (0, 1u64 << 32),
        (0, u64::MAX),
        (u64::MAX, u64::MAX),
        (1u64 << 40, (1u64 << 40) + 3),
    ] {
        for extra in [0u32, 1, 5, u32::MAX] {
            let n = (end as u128 + 1).saturating_sub(start as u128);
            let more = end.saturating_sub(start) as u128 + extra as u128;
            let bounds = |n: u128| (n.min(u32::MAX as u128) as u32, u32::try_from(n).ok());
            let (lo, hi) = bounds(n);
            let (l2, h2) = bounds(more);
            pair.returns("capacity", (start, end, extra), (lo, hi, l2, h2));
        }
    }
}

#[test]
fn reverse_take_skip_stride_and_zip_agree_on_the_last_retained_item() {
    let pair = Pair::new("trails");
    for n in [0u32, 1, 2, 3, 4, 5, u32::MAX] {
        for stride in [0u32, 1, 2, 3, 4, 6, u32::MAX] {
            if stride == 0 {
                pair.rejects("trim", (n, stride));
                continue;
            }
            let push = |s, x| s * 10 + x;
            let a = (1u32..5).take(n as usize).rev().fold(0u32, push);
            let b = (1u32..5).skip(n as usize).rev().fold(0u32, push);
            let c = (1u32..5).step_by(stride as usize).rev().fold(0u32, push);
            let seen = if n == 0 { 0u32 } else { 4 };
            pair.returns("trim", (n, stride), (a, b, c, seen));
        }
    }
    for [a, b, c] in rows() {
        pair.returns("pairs", (a, b, c), (b ^ 8).rotate_left(1) ^ a ^ 7);
    }
}
