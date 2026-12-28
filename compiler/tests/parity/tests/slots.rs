use super::Pair;

#[test]
fn the_numeric_slot_returns_the_old_and_saturated_balance() {
    let guests = Pair::new("slots");
    for start in [0u32, 9, u32::MAX - 1, u32::MAX] {
        for amount in [0, 1, 5, u32::MAX] {
            guests.returns(
                "credit",
                (start, amount),
                (start, start.saturating_add(amount)),
            );
        }
    }
}

#[test]
fn the_same_generic_slot_preserves_the_boolean_tags() {
    let guests = Pair::new("slots");
    for before in [false, true] {
        guests.returns("activate", (before,), (before, true));
    }
}
