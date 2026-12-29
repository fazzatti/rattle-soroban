use super::Pair;

#[test]
fn invalid_utf8_and_an_invalid_window_leave_the_source_unchanged() {
    let guests = Pair::new("spans");
    for valid in [false, true] {
        for whole in [false, true] {
            let expected = if valid && whole { 98u32 } else { 66u32 };
            guests.returns("normalize", (valid, whole), expected);
        }
    }
}

#[test]
fn checked_splits_update_both_halves_or_neither() {
    let guests = Pair::new("spans");
    guests.returns("partition", (true,), 34u32);
    guests.returns("partition", (false,), 58u32);
}

#[test]
fn overlapping_and_out_of_bounds_selections_are_atomic() {
    let guests = Pair::new("spans");
    for (first, second) in [(0u32, u32::MAX), (14, 3)] {
        for at in [0u32, 1, 2, u32::MAX] {
            let expected = if at == 1 {
                (second, first, true)
            } else {
                (first, second, false)
            };
            guests.returns("exchange", (first, second, at), expected);
        }
    }
}
