use super::Pair;

#[test]
fn one_record_type_can_track_a_limit_and_a_flag() {
    let guests = Pair::new("revisions");
    for (start, next) in [(0u32, u32::MAX), (8, 2), (7, 7)] {
        for enabled in [false, true] {
            guests.returns(
                "update",
                (start, next, enabled),
                (start, next, false, enabled),
            );
        }
    }
}

#[test]
fn a_const_generic_history_keeps_its_bounds() {
    let guests = Pair::new("revisions");
    guests.returns("choose", (7u32, 9u32, 0u32), 7u32);
    guests.returns("choose", (7u32, 9u32, 1u32), 9u32);
    for index in [2u32, u32::MAX] {
        guests.rejects("choose", (7u32, 9u32, index));
    }
}
