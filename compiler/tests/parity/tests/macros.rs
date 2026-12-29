//! Check arithmetic, hygiene and an instance-storage high-water mark through
//! both the annotated guest and the migrated Rust source.
use super::Pair;

#[test]
fn recorded_totals_do_not_capture_the_callers_subtotal() {
    let p = Pair::new("macros");
    p.returns("fees", (10u32, 4u32), (13u32, 5u32, 10u32));
    p.returns("snapshot", (7u32, 4u32), (7u32, 4u32, 7u32));
    for a in [0u32, 1, 2, 3, 9, 11, 12, u32::MAX - 2, u32::MAX] {
        for b in [0u32, 1, 9, u32::MAX] {
            let gross = a.saturating_add(b).saturating_add(2);
            p.returns(
                "fees",
                (a, b),
                (gross.saturating_sub(3), gross.saturating_sub(11), a),
            );
            p.returns("snapshot", (a, b), (a, b, a.max(b).max(1)));
        }
    }
}

#[test]
fn a_call_in_a_macro_is_still_a_storage_effect() {
    let p = Pair::new("macros");
    let mut high = 0u32;
    for n in [7u32, 3, 0, 4, 7, 8, u32::MAX, 0] {
        high = high.max(n);
        p.returns("record", (n,), high);
    }
}
