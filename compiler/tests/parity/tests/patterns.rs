use super::Pair;
use soroban_sdk::symbol_short;

#[test]
fn every_interval_boundary_including_machine_extremes() {
    let p = Pair::new("patterns");
    for (amount, bracket) in [
        (i64::MIN, -2i32),
        (i64::MIN + 1, -1),
        (-1, -1),
        (0, 0),
        (1, 1),
        (99, 1),
        (100, 2),
        (i64::MAX, 2),
    ] {
        p.returns("bracket", (amount,), bracket);
    }
}

#[test]
fn fall_through_on_the_wrong_variant_payload_or_guard() {
    let p = Pair::new("patterns");
    for n in [0u32, 1, 97, 999, 1000, u32::MAX] {
        for cap in [0u32, 97, u32::MAX] {
            let accepted = (n <= cap).then_some(n);
            p.returns("quote", ((symbol_short!("Cash"), n), cap), accepted);
            p.returns("quote", ((symbol_short!("Credit"), n), cap), accepted);
            for k in [0u32, 1, 2, 3] {
                let expected = accepted.filter(|v| (1..=999).contains(v) && (1..=2).contains(&k));
                p.returns("quote", ((symbol_short!("Limit"), n, k), cap), expected);
            }
        }
    }
    p.returns("quote", ((symbol_short!("Decline"),), 10u32), None::<u32>);
}

#[test]
fn overlapping_alternatives_retry_guards_in_order() {
    let p = Pair::new("patterns");
    for n in (0u32..=9).chain([u32::MAX]) {
        let count = u32::from(n <= 5) + u32::from((3..=7).contains(&n));
        p.returns("retry", (n,), (count, if count == 2 { n } else { 0 }));
    }
    for a in [0u32, 1, 4, 9, 10, u32::MAX] {
        for b in [0u32, 1, 9, 10, u32::MAX] {
            p.returns("allowed", (a, b), a <= b && b <= 9 && (a > 0 || b == 0));
            for c in [0u32, 1, u32::MAX] {
                let x = if c == 1 {
                    Some(a)
                } else if a == 1 {
                    Some(c)
                } else if a == 0 && c == 0 && b != 0 {
                    Some(b)
                } else {
                    None
                };
                p.returns("ends", (a, b, c), x);
            }
        }
    }
}

#[test]
fn let_chains_preserve_the_outer_binding_and_skip_missing_values() {
    let p = Pair::new("patterns");
    for notice in [None, Some(0u32), Some(5), Some(u32::MAX)] {
        for step in [0u32, 1, 5, u32::MAX] {
            let value = notice
                .filter(|n| *n > 0)
                .and_then(|n| n.checked_add(step))
                .unwrap_or(7);
            p.returns("chain", (notice, step), value);
        }
    }
    for n in (0u32..8).chain([u32::MAX]) {
        let m = n.min(6).saturating_sub(1);
        p.returns("consume", (n,), m.saturating_sub(1) * m / 2);
    }
}
