use super::Pair;
use soroban_sdk::{map, vec, Bytes, IntoVal, Val, Vec};

#[test]
fn qualified_unwrap_checks_only_the_items_actually_consumed() {
    let p = Pair::new("streams");
    let e = p.env();
    let empty = Vec::<u32>::new(e);
    p.returns("edges", (empty.clone(),), (None::<u32>, None::<u32>, 0u32));
    p.returns("prefix", (empty,), 0u64);
    p.returns("edges", (vec![e, 7u32],), (Some(7u32), None::<u32>, 0u32));
    p.returns("prefix", (vec![e, u32::MAX, u32::MAX],), 8589934590u64);
    let good: Val = 19u32.into_val(e);
    let bad: Val = false.into_val(e);
    let middle = vec![e, good, bad, good];
    p.returns("edges", (middle.clone(),), (Some(19u32), Some(19u32), 1u32));
    p.rejects("prefix", (middle,));
    let tail = vec![e, good, good, bad];
    p.returns("prefix", (tail.clone(),), 38u64);
    p.rejects("edges", (tail,));
    p.rejects("edges", (vec![e, bad, good],));
}

const ROWS: &[&[u32]] = &[&[], &[0], &[2, 9, 2], &[u32::MAX, 0, 2, 1], &[5, 6, 7, 8]];

#[test]
fn sum_preserves_checked_overflow_and_iterator_order() {
    let p = Pair::new("streams");
    for &row in ROWS {
        let v = Vec::from_slice(p.env(), row);
        for floor in [0u32, 2, u32::MAX] {
            let sum: u64 = row.iter().map(|x| u64::from(x.saturating_sub(floor))).sum();
            if let Ok(n) = u32::try_from(sum) {
                p.returns("total", (v.clone(), floor), n);
            } else {
                p.rejects("total", (v.clone(), floor));
            }
        }
        let weighted = row.iter().enumerate().fold(0u32, |s, (i, n)| {
            s.wrapping_add(n.wrapping_mul(i as u32 + 1))
        });
        p.returns("weighted", (v.clone(),), weighted);
        let backwards = row.iter().rfold(0u32, |s, n| s.rotate_left(1) ^ n);
        p.returns("roll", (v,), backwards);
    }
}

#[test]
fn early_terminals_stop_on_the_selected_item() {
    let p = Pair::new("streams");
    for &row in ROWS {
        let v = Vec::from_slice(p.env(), row);
        for n in [0u32, 2, u32::MAX] {
            let first = row.iter().copied().find(|x| *x >= n);
            p.returns("first_full", (v.clone(), n), first);
            let pos = row.iter().position(|x| *x == n).map(|i| i as u32);
            p.returns(
                "checks",
                (v.clone(), n),
                (row.contains(&n), row.iter().all(|x| *x <= n), pos),
            );
        }
        p.returns(
            "last_safe",
            (v,),
            row.iter().rev().find_map(|n| n.checked_mul(2)),
        );
    }
}

#[test]
fn empty_and_nonempty_reductions_have_distinct_wire_values() {
    let p = Pair::new("streams");
    for &row in ROWS {
        let v = Vec::from_slice(p.env(), row);
        let min = row.iter().copied().min();
        let max = row.iter().copied().max();
        let sum = row.iter().copied().reduce(u32::saturating_add);
        p.returns("bounds", (v.clone(),), (min, max, sum));
        p.returns("count", (v,), row.len() as u32);
    }
}

#[test]
fn paginate_without_reading_the_next_item() {
    let p = Pair::new("streams");
    for &row in ROWS {
        let v = Vec::from_slice(p.env(), row);
        for (start, limit) in [
            (0u32, 0u32),
            (0, 4),
            (1, 2),
            (3, 3),
            (u32::MAX, 0),
            (1, u32::MAX),
        ] {
            let total: u64 = row
                .iter()
                .skip(start as usize)
                .take(limit as usize)
                .map(|n| u64::from(*n))
                .sum();
            p.returns("page", (v.clone(), start, limit), total);
        }
        let sum = row.iter().take(2).copied().fold(0u32, u32::saturating_add);
        p.returns("head", (v,), sum);
    }
    let long = vec![p.env(), 4u32, 7, 1, 1, 1];
    p.returns("head", (long.clone(),), 11u32);
    p.rejects("page", (long, 0u32, 1u32));
}

#[test]
fn invalid_wire_items_are_skipped_only_for_fallible_or_short_circuit_paths() {
    let p = Pair::new("streams");
    let e = p.env();
    let v: Vec<Val> = vec![
        e,
        4u32.into_val(e),
        5u32.into_val(e),
        false.into_val(e),
        7u32.into_val(e),
    ];
    p.returns("count", (v.clone(),), 3u32);
    p.returns("head", (v.clone(),), 9u32);
    p.returns("first_full", (v.clone(), 4u32), Some(4u32));
    p.returns("last_safe", (v.clone(),), Some(14u32));
    p.rejects("first_full", (v.clone(), 6u32));
    p.rejects("total", (v, 0u32));
}

#[test]
fn map_entries_byte_strides_and_unsigned_maxima() {
    let p = Pair::new("streams");
    let e = p.env();
    for data in [&[][..], &[1, 2], &[255, 0, 8, 255]] {
        p.returns(
            "bytes",
            (Bytes::from_slice(e, data),),
            data.iter().step_by(2).map(|v| u32::from(*v)).sum::<u32>(),
        );
    }
    p.returns(
        "entries",
        (map![e, (1u32, 3u32), (2u32, 2u32), (9u32, 1u32)],),
        10u32,
    );
    for n in [0u32, 10, u32::MAX - 2, u32::MAX - 1, u32::MAX] {
        p.returns("range", (n,), n.saturating_add(2) - n + 1);
    }
}
