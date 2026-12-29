//! Search probes, ordering callbacks and in-place updates on Rust slices.
use super::Pair;
use soroban_sdk::Vec;
use std::cmp::Ordering;

const LIMITS: [u32; 7] = [0, 1, 2, 3, 4, 5, u32::MAX];
const SIGNED: [[i32; 4]; 6] = [
    [i32::MIN, -1, 0, i32::MAX],
    [4, 3, 2, 1],
    [0, -1, 2, -3],
    [3, 3, 3, 3],
    [3, 1, 4, 2],
    [i32::MAX, 0, i32::MIN, i32::MIN],
];

#[test]
fn ties_alone_execute_the_fallback() {
    let p = Pair::new("ranking");
    for a in [i32::MIN, -1, 0, 1, i32::MAX] {
        for b in [i32::MIN, -1, 0, 1, i32::MAX] {
            for favor in [false, true] {
                let sign = match a.cmp(&b) {
                    Ordering::Less => -1i32,
                    Ordering::Equal => i32::from(favor),
                    Ordering::Greater => 1,
                };
                p.returns(
                    "compare",
                    (a, b, favor),
                    (
                        a == b,
                        a != b,
                        a < b,
                        a > b,
                        a <= b,
                        a >= b,
                        sign,
                        u32::from(a == b),
                    ),
                );
            }
        }
    }
}

#[test]
fn duplicate_keys_and_extreme_values_survive_sorting() {
    let p = Pair::new("ranking");
    for [a, b, c, d, f] in [
        [0u32; 5],
        [u32::MAX, 1, 0, 1, u32::MAX],
        [5, 4, 3, 2, 1],
        [1, 2, 3, 4, 5],
        [33, 22, 20, 11, 22],
        [11, 21, 31, 41, 51],
        [99, 14, 70, 36, 19],
    ] {
        let mut data = [a, b, c, d, f];
        data.sort_unstable();
        p.returns("sort", (a, b, c, d, f), Vec::from_array(p.env(), data));
        let mut tickets = [a, b, c, d];
        let mut calls = 0u32;
        tickets.sort_unstable_by_key(|x| {
            calls += 1;
            *x % 10
        });
        p.returns(
            "tickets",
            (a, b, c, d),
            (Vec::from_array(p.env(), tickets), calls),
        );
    }
}

#[test]
fn key_comparisons_stop_exactly_when_the_prefix_fails() {
    let p = Pair::new("ranking");
    for [a, b, c, d] in SIGNED {
        for n in LIMITS {
            let args = (a, b, c, d, n);
            if n > 4 {
                p.rejects("ordered", args);
                p.rejects("descending", args);
                continue;
            }
            let mut data = [a, b, c, d];
            let part = &mut data[..n as usize];
            let mut keys = 0u32;
            let by_abs = part.is_sorted_by_key(|v| {
                keys += 1;
                v.unsigned_abs()
            });
            p.returns(
                "ordered",
                args,
                (
                    part.is_sorted(),
                    part.is_sorted_by(|x, y| x >= y),
                    by_abs,
                    keys,
                ),
            );
            let mut calls = 0u32;
            part.sort_unstable_by(|x, y| {
                calls += 1;
                y.cmp(x)
            });
            p.returns("descending", args, (Vec::from_array(p.env(), data), calls));
        }
    }
}

#[test]
fn probe_trace_distinguishes_duplicate_keys_and_misses() {
    let p = Pair::new("ranking");
    for n in [0u32, 1, 2, 3, 4, 5, 6, 7, u32::MAX] {
        for k in [0u32, 1, 2, 3, 4, 6, 8, 9, 10, u32::MAX] {
            if n > 6 {
                p.rejects("locate", (k, n));
                p.rejects("trace", (k, n));
                continue;
            }
            let data = &[1u32, 3, 3, 3, 6, 9][..n as usize];
            let answer = data.binary_search(&k);
            p.returns(
                "locate",
                (k, n),
                (
                    answer.is_ok(),
                    answer.unwrap_or_else(|i| i) as u32,
                    data.partition_point(|v| *v < k) as u32,
                    data.partition_point(|v| *v <= k) as u32,
                ),
            );
            let items = &[10u32, 30, 31, 32, 60, 90][..n as usize];
            let mut trace = 0u32;
            let pos = items.binary_search_by(|v| {
                trace = trace * 100 + *v;
                (*v / 10).cmp(&k)
            });
            p.returns(
                "trace",
                (k, n),
                (
                    pos.ok().map(|i| i as u32),
                    pos.err().map(|i| i as u32),
                    trace,
                ),
            );
        }
    }
}

#[test]
fn direct_slice_and_field_updates_have_a_single_destination() {
    let p = Pair::new("ranking");
    for (a, b, c) in [(11u32, 22u32, 33u32), (0, 1, 2), (u32::MAX, 0, 5)] {
        for n in LIMITS {
            if n > 3 {
                p.rejects("edit", (a, b, c, n));
                continue;
            }
            let mut data = [a, b, c];
            let mut other = [0u32, 1, 2, 3];
            data[..n as usize].swap_with_slice(&mut other[1..1 + n as usize]);
            data[..n as usize].reverse();
            let previous = std::mem::replace(&mut data[0], other[1]);
            data.swap(0, 1);
            p.returns(
                "edit",
                (a, b, c, n),
                (Vec::from_array(p.env(), data), previous, 1u32),
            );
        }
    }
}
