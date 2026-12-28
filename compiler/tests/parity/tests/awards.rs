use super::Pair;

#[test]
fn named_requests_and_occupied_edits_preserve_key_and_previous_value() {
    let p = Pair::new("awards");
    for (id, amount) in [
        (0u32, 0u32),
        (1, 5),
        (1, 0),
        (7, 2),
        (u32::MAX, u32::MAX),
        (0, u32::MAX),
    ] {
        p.returns("ledger", (id, amount), (id, amount, amount ^ 3));
        p.returns(
            "pending",
            (id, amount),
            ((id ^ amount).wrapping_mul(2), 1u32),
        );
        p.returns(
            "revise",
            (id, amount),
            (id, amount, amount ^ 7, amount.wrapping_add(1)),
        );
    }
}

#[test]
fn vacant_keys_and_consuming_entries_observe_the_correct_match_arm() {
    let p = Pair::new("awards");
    for id in [0u32, 1, 2, 7, u32::MAX] {
        for amount in [0u32, 1, 5, u32::MAX] {
            p.returns("claim", (id, amount), if id == 1 { amount } else { id });
            let before = if id == 1 { 5 } else { id };
            p.returns("credit", (id, amount), before ^ amount);
            p.returns("archive", (id, amount), amount);
        }
    }
}

#[test]
fn priority_cancellation_removes_the_repriced_item_even_if_it_lost() {
    let p = Pair::new("awards");
    for (a, b) in [(5u32, 2u32), (0, 0), (4, 7), (u32::MAX, 1), (1, u32::MAX)] {
        for fee in [0u32, 1, 3, 5, u32::MAX] {
            p.returns("cancel", (a, b, fee), (a.max(b), fee, a.min(b)));
        }
    }
}
