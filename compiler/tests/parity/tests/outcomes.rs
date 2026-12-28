//! Optional balances, locally recoverable failures and updates through borrows.
use super::Pair;

const CASES: [Option<u32>; 5] = [None, Some(0), Some(2), Some(u32::MAX - 1), Some(u32::MAX)];

#[test]
fn a_failed_take_keeps_the_edited_value_and_an_empty_slot_skips_the_callback() {
    let pair = Pair::new("outcomes");
    for value in CASES {
        for limit in [0u32, 3, u32::MAX] {
            for release in [false, true] {
                let next = value.map(|amount| amount.saturating_add(1));
                let take = release && next.is_some_and(|amount| amount <= limit);
                let slots = if take { (next, None) } else { (None, next) };
                pair.returns(
                    "reserve",
                    (value, limit, release),
                    (slots.0, slots.1, u32::from(value.is_some())),
                );
            }
            let updated = value.unwrap_or(limit).saturating_add(2);
            pair.returns(
                "insert",
                (value, limit),
                (
                    updated,
                    updated,
                    if value.is_none() { 3u32 } else { 2 },
                    Some(limit),
                    limit.saturating_add(1),
                ),
            );
        }
    }
}

#[test]
fn all_reference_forms_and_iterators_preserve_absence_and_write_back_to_the_owner() {
    let pair = Pair::new("outcomes");
    for value in CASES {
        let a = value.unwrap_or(0);
        let b = value.map_or(0, |x| x.saturating_add(1));
        let c = value.map_or(0, |x| x.saturating_add(2));
        pair.returns("view", (value,), (a, a, a, a, b));
        pair.returns("pinned", (value,), (a, c, u32::from(value.is_some())));
        pair.returns(
            "receipt",
            (value,),
            (a, a, a, b, if value.is_none() { 6u32 } else { c }),
        );
    }
}

#[test]
fn nested_optional_and_fallible_inputs_select_the_correct_error() {
    let pair = Pair::new("outcomes");
    for value in CASES {
        for valid in [false, true] {
            for accepted in [false, true] {
                let total = if valid { value.unwrap_or(0) } else { 9u32 };
                let selected = if !valid {
                    13u32
                } else if accepted {
                    total.saturating_add(1)
                } else {
                    12u32
                };
                pair.returns(
                    "nested",
                    (value, valid, accepted),
                    (if valid { value } else { None }, total, selected),
                );
            }
        }
        for next in CASES {
            pair.returns(
                "reconcile",
                (value, next),
                (
                    value.and(next).unwrap_or(0),
                    value.or(next).unwrap_or(0),
                    value,
                    if next.is_none() { Some(4u32) } else { None },
                    value.unwrap_or(3),
                ),
            );
        }
    }
}

#[test]
fn swap_and_replace_act_through_the_original_binding() {
    let pair = Pair::new("outcomes");
    for a in [0u32, 1, u32::MAX] {
        for b in [0u32, 4, u32::MAX] {
            pair.returns("reorder", (a, b), (b, a, 0u32, 7u32));
        }
    }
}

#[test]
fn early_exit_preserves_only_the_prefix_before_the_following_reverse_walk() {
    let pair = Pair::new("outcomes");
    for (a, b, c) in [
        (1u32, 2u32, 3u32),
        (2, 2, 2),
        (0, 1, 2),
        (u32::MAX, 0, 1),
        (1, 0, u32::MAX),
        (u32::MAX, u32::MAX, u32::MAX),
    ] {
        let mut xs = [a, b, c];
        let mut found = None;
        for v in &mut xs {
            *v = v.saturating_add(1);
            if *v == 3 {
                found = Some(3u32);
                break;
            }
        }
        let mut reverse = None;
        for v in xs.iter_mut().rev() {
            *v = v.saturating_add(2);
            if *v < u32::MAX {
                reverse = Some(*v);
                break;
            }
        }
        pair.returns("stop", (a, b, c), (found, reverse, xs[0], xs[1], xs[2]));
    }
}

#[test]
fn ref_patterns_and_typed_constructors_handle_both_arms() {
    let pair = Pair::new("outcomes");
    for value in CASES {
        for n in [0u32, 1, 2, 3, u32::MAX] {
            pair.returns("release", (value, n), value.map(|v| v.saturating_add(n)));
            let amount = value.map_or_else(|| n.saturating_add(1), |v| v.saturating_sub(n));
            pair.returns("redeem", (value, n), (value.is_some(), amount));
        }
    }
}
