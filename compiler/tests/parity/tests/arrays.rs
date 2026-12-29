use super::Pair;
use soroban_sdk::{Bytes, BytesN, Vec};

#[test]
fn generic_get_and_index_preserve_distinct_bounds_semantics() {
    let p = Pair::new("arrays");
    for row in [[-8i64, 0, 27], [i64::MIN, 1, i64::MAX]] {
        for i in [0u32, 1, 2, 3, u32::MAX] {
            p.returns(
                "quotes",
                (row[0], row[1], row[2], i),
                (
                    row.get(i as usize).copied(),
                    row.contains(&0),
                    row[0],
                    row[2],
                ),
            );
            let args = (17u32, 91u32, i);
            if i < 2 {
                p.returns("pick", args, [17u32, 91][i as usize]);
            } else {
                p.rejects("pick", args);
            }
        }
    }
}

#[test]
fn update_checks_bounds_and_overflow() {
    let p = Pair::new("arrays");
    for i in [0u32, 1, 2, u32::MAX] {
        for x in [0u32, 1, u32::MAX] {
            let mut row = [0u32, u32::MAX];
            let args = (row[0], row[1], i, x);
            if let Some(n) = row.get(i as usize).and_then(|n| n.checked_add(x)) {
                row[i as usize] = n;
                p.returns("update", args, (row[0], row[1]));
            } else {
                p.rejects("update", args);
            }
        }
    }
    for i in [0u32, 1, 2, u32::MAX] {
        for j in [0u32, 1, 2, 3] {
            let mut row = [u32::MAX, 9, 0];
            let args = (row[0], row[1], i, j);
            if i < 3 && j < 3 {
                row.swap(i as usize, j as usize);
                row.reverse();
                p.returns("reorder", args, Vec::from_array(p.env(), row));
            } else {
                p.rejects("reorder", args);
            }
        }
    }
}

#[test]
fn fixed_bytes_truncate_and_write_in_source_order() {
    let p = Pair::new("arrays");
    for (x, y) in [(0u32, 0u32), (1, 3), (255, 511), (u32::MAX, 256)] {
        let packet = Bytes::from_slice(p.env(), &[0, x as u8, y as u8]);
        let tail = BytesN::from_array(p.env(), &[x as u8; 3]);
        p.returns("packet", (x, y), (packet, tail));
        for i in [0u32, 1, 2, 3, 4, u32::MAX] {
            if i >= 4 {
                p.rejects("codes", (x, y, i));
                continue;
            }
            let mut data = [0u8; 4];
            data[i as usize] = x as u8;
            data[2] ^= y as u8;
            p.returns("codes", (x, y, i), BytesN::from_array(p.env(), &data));
        }
    }
}

#[test]
fn array_callbacks_match_independent_wrapping_arithmetic() {
    let p = Pair::new("arrays");
    for base in [0u32, 1, 17, u32::MAX] {
        for step in [0u32, 2, 10_000, u32::MAX] {
            let sum: u128 = (0..3)
                .map(|i| {
                    let n = (u128::from(base) + i * u128::from(step)) & u128::from(u32::MAX);
                    n * n
                })
                .sum();
            p.returns("series", (base, step), sum as u32);
        }
        p.returns(
            "digest",
            (base,),
            base ^ base.rotate_left(1) ^ base.rotate_left(2) ^ base.rotate_left(3),
        );
    }
}

#[test]
fn shared_array_predicates_distinguish_the_two_reference_layers() {
    let p = Pair::new("arrays");
    for (a, b) in [(0u32, 1u32), (5, 2), (u32::MAX, u32::MAX)] {
        for min in [0u32, 3, u32::MAX] {
            let result = (if a >= min { a } else { 0 }).wrapping_add(if b >= min { b } else { 0 });
            p.returns("select", (a, b, min), result);
        }
    }
}
