use super::Pair;
use soroban_sdk::{map, symbol_short, Env, Map, Symbol};

fn receipt(env: &Env, left: u32, attempts: u32) -> Map<Symbol, u32> {
    map![
        env,
        (symbol_short!("attempts"), attempts),
        (symbol_short!("left"), left)
    ]
}

#[test]
fn failed_debits_still_update_the_attempt_count() {
    let guests = Pair::new("receivers");
    for (value, request, cap) in [
        (16u32, 5u32, 4u32),
        (16, 5, 40),
        (16, 19, 4),
        (0, 0, 1),
        (0, 1, 0),
        (u32::MAX, u32::MAX, 1),
        (u32::MAX, 0, u32::MAX),
    ] {
        let accepted = request <= value;
        let after = value.checked_sub(request).unwrap_or(value);
        guests.returns(
            "spend",
            (value, request, cap),
            (
                receipt(guests.env(), after.saturating_sub(cap), 2),
                accepted,
            ),
        );
    }
}

#[test]
fn consuming_a_wire_record_preserves_unmodified_fields() {
    let guests = Pair::new("receivers");
    let env = guests.env();
    for (left, extra) in [(0u32, 9u32), (8, 2), (1, u32::MAX - 1)] {
        guests.returns(
            "grant",
            (receipt(env, left, 3), extra),
            receipt(env, left + extra, 3),
        );
    }
    guests.rejects("grant", (receipt(env, u32::MAX, 7), 1u32));
}
