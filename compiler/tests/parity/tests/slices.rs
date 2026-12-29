//! Dynamic Rust slice bounds and writes into the original array.
use super::Pair;
use soroban_sdk::{Bytes, Vec};

const EDGES: [u32; 7] = [0, 1, 2, 3, 4, 5, u32::MAX];
const PRIMES: [u32; 4] = [2, 3, 5, 7];

#[test]
fn mapping_and_destructuring_borrowed_elements_preserves_the_order() {
    let p = Pair::new("slices");
    for (a, b) in [(1u32, 3u32), (u32::MAX, 0), (2, 2), (5, u32::MAX)] {
        for k in EDGES {
            let first = a.saturating_add(k);
            let second = b.saturating_add(k);
            p.returns(
                "adjust",
                (a, b, k),
                (a, b, second, first, first.saturating_add(second)),
            );
            p.returns("swap", (a, b, k), (k, b, a));
            let mut arr = [a.saturating_sub(1), 0, b.saturating_add(1)];
            if k < 3 {
                arr[k as usize] = 8;
            }
            p.returns("edges", (a, b, k), (arr[0], arr[1], arr[2], k < 3));
        }
    }
}

#[test]
fn indexing_and_optional_ranges_differ_on_invalid_bounds() {
    let p = Pair::new("slices");
    for lo in EDGES {
        for hi in EDGES {
            let bounds = lo as usize..hi as usize;
            if let Some(part) = PRIMES.get(bounds.clone()) {
                p.returns(
                    "window",
                    (lo, hi),
                    (
                        part.first().copied(),
                        part.last().copied(),
                        part.len() as u32,
                        part.is_empty(),
                        part.contains(&5),
                    ),
                );
            } else {
                p.rejects("window", (lo, hi));
            }
            let inclusive = PRIMES
                .get(lo as usize..=hi as usize)
                .map(|v| v.len() as u32);
            p.returns(
                "lookup",
                (lo, hi),
                (inclusive, PRIMES.get(lo as usize).copied()),
            );
            let mut bytes = [1u8, 2, 3, 4];
            if let Some(items) = bytes.get_mut(bounds) {
                items.fill(8);
            }
            p.returns("mark", (lo, hi), Bytes::from_slice(p.env(), &bytes));
        }
    }
}

#[test]
fn changing_a_window_preserves_both_sides_and_rejects_invalid_lengths() {
    let p = Pair::new("slices");
    for k in EDGES {
        let i = k as usize;
        for right in [false, true] {
            if i <= 4 {
                let mut expected = PRIMES;
                if right {
                    expected.rotate_right(i)
                } else {
                    expected.rotate_left(i)
                }
                p.returns("rotate", (k, right), Vec::from_array(p.env(), expected));
            } else {
                p.rejects("rotate", (k, right));
            }
        }
        if i <= 2 {
            let mut a = [1u32, 2, 3, 4];
            let mut b = [6u32, 7];
            a[i..i + 2].swap_with_slice(&mut b);
            p.returns(
                "exchange",
                (k,),
                (Vec::from_array(p.env(), a), Vec::from_array(p.env(), b)),
            );
        } else {
            p.rejects("exchange", (k,));
        }
        if i == 2 {
            p.returns("replace", (k,), Vec::from_array(p.env(), [6u32, 6, 7]));
        } else {
            p.rejects("replace", (k,));
        }
    }
}

#[test]
fn copies_use_a_snapshot_even_when_the_ranges_overlap() {
    let p = Pair::new("slices");
    for (start, end) in [
        (0u32, 0u32),
        (4, 4),
        (0, 3),
        (1, 4),
        (0, 4),
        (2, 1),
        (1, 5),
        (u32::MAX, 0),
    ] {
        for dest in EDGES {
            if start <= end && end <= 4 && dest <= 4 - (end - start) {
                let mut data = [2u8, 3, 5, 7];
                data.copy_within(start as usize..end as usize, dest as usize);
                p.returns(
                    "shift",
                    (start, end, dest),
                    Bytes::from_slice(p.env(), &data),
                );
            } else {
                p.rejects("shift", (start, end, dest));
            }
        }
    }
}

#[test]
fn matching_prefixes_and_suffixes_can_be_stripped_independently() {
    let p = Pair::new("slices");
    for a in [1u32, 2, u32::MAX] {
        for b in [1u32, 3, u32::MAX] {
            p.returns(
                "trim",
                (a, b),
                (
                    a == 1,
                    b == 3,
                    if a == 1 { b } else { 0 },
                    if b == 3 { a } else { 0 },
                ),
            );
        }
    }
}
