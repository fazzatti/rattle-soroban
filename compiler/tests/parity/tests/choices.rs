//! Observable evaluation order and short-circuiting across Rust callbacks.
use super::{Error, Pair};

#[test]
fn expired_limits_and_absent_approvals_do_not_spend() {
    let p = Pair::new("choices");
    for limit in [None, Some(0u32), Some(4), Some(u32::MAX)] {
        for now in [0u32, 4, u32::MAX] {
            for active in [false, true] {
                let left = match limit {
                    Some(n) if active && n > 0 && now <= n && n - now < u32::MAX => Some(n - now),
                    _ => None,
                };
                p.returns("allowance", (limit, now, active), left);
            }
            p.returns(
                "expires",
                (limit, now),
                (
                    matches!(limit, Some(n) if now >= n),
                    !matches!(limit, Some(n) if now >= n),
                    limit.unwrap_or(0).saturating_sub(now),
                ),
            );
        }
    }
}

#[test]
fn option_products_only_emit_two_values_if_both_were_set() {
    let p = Pair::new("choices");
    for a in [None, Some(0u32), Some(u32::MAX)] {
        for b in [None, Some(4u32)] {
            p.returns("choose", (a, b), (a.or(b), a.and(b), a.xor(b)));
            let wide = b.map(|n| u64::MAX - u64::from(n));
            p.returns("both", (a, wide), a.zip(wide).unzip());
        }
    }
}

#[test]
fn evaluate_eager_defaults_once_and_call_only_selected_closures() {
    let p = Pair::new("choices");
    for (a, enabled, n, m, count) in [
        (None, false, 0u32, 0u32, 14u32),
        (Some(8u32), false, 8, 8, 12),
        (None, true, 6, 6, 13),
        (Some(8), true, 8, 6, 12),
    ] {
        p.returns("defaulted", (a, enabled, 6u32), (n, m, count));
    }
}

#[test]
fn translate_checked_errors_before_the_soroban_return_boundary() {
    let p = Pair::new("choices");
    for a in [
        None,
        Some(0u32),
        Some(7),
        Some(u32::MAX / 2),
        Some(u32::MAX),
    ] {
        p.returns(
            "observe",
            (a,),
            (a.unwrap_or(1), a.unwrap_or(0) > 0, a.is_none()),
        );
        p.returns("recover", (a,), a.unwrap_or(8).saturating_add(1));
        if let Some(n) = a.filter(|n| *n <= u32::MAX / 2) {
            p.returns("fee", (a,), n);
        } else {
            assert_eq!(p.compare("fee", (a,)), Err(Error::from_contract_error(6)));
        }
        if let Some(n) = a {
            p.returns("demand", (a,), n);
        } else {
            p.rejects("demand", (a,));
        }
    }
}

#[test]
fn local_returns_residuals_and_loop_values_keep_their_destination() {
    let p = Pair::new("choices");
    for n in [0u32, 1, 2, 3, 4, u32::MAX - 1, u32::MAX] {
        p.returns(
            "select",
            (n,),
            (if n < 4 { n } else { 5 }, n.saturating_add(1).min(4)),
        );
        p.returns("first", (n,), n.min(3));
        p.returns("try_next", (n, true), n.checked_add(1).unwrap_or(77));
        p.returns("try_next", (n, false), 77u32);
    }
}

#[test]
fn a_label_can_skip_or_end_the_whole_outer_iteration() {
    let p = Pair::new("choices");
    for skip in 0u32..5 {
        for stop in 0u32..5 {
            let pages = if stop == skip { 4 } else { stop };
            let full = pages - u32::from(skip < pages);
            p.returns("schedule", (skip, stop), full * 3 + u32::from(pages < 4));
        }
    }
}

#[test]
fn returning_from_an_update_commits_the_selected_value_before_resuming() {
    let p = Pair::new("choices");
    for (n, replace, stored) in [
        (8u32, false, 8u32),
        (7, false, 8),
        (0, true, 0),
        (9, false, 0),
        (u32::MAX, true, u32::MAX),
    ] {
        p.returns("save", (n, replace), (stored, n));
    }
}

#[test]
fn eager_boolean_operands_run_for_all_four_input_pairs() {
    let p = Pair::new("choices");
    for a in [false, true] {
        for b in [false, true] {
            p.returns("policy", (a, b), (a && b, a || b, a != b, 3u32));
        }
    }
}
