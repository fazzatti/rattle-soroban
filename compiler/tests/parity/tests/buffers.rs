use super::Pair;

#[test]
fn safe_initialization_and_fixed_array_transfers_preserve_limits() {
    let guests = Pair::new("buffers");
    for (first, second) in [(0u32, u32::MAX), (5, 2), (9, 9), (u32::MAX, 1)] {
        guests.returns("settle", (first, second), first.saturating_sub(second));
        guests.returns("total", (first, second), first.saturating_add(second));
        guests.returns("route", (first, second, false), (first, second));
        guests.returns("route", (first, second, true), (second, first));
    }
}

#[test]
fn a_failed_probe_keeps_the_box_and_a_detached_slot_is_non_null() {
    let guests = Pair::new("buffers");
    for code in [0u32, 2, u32::MAX - 1, u32::MAX] {
        guests.returns("retry", (code,), code.saturating_add(1));
        guests.returns("detached", (code,), true);
    }
}
