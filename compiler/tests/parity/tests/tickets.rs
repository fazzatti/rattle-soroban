use super::Pair;

#[test]
fn redemption_preserves_unspent_units_and_frozen_tickets() {
    let guests = Pair::new("tickets");
    for kind in [0u32, 1, 2, 3, u32::MAX] {
        for (balance, requested) in [(0u32, 1u32), (7, 3), (2, 3), (u32::MAX, u32::MAX)] {
            let paid = requested.min(balance);
            let expected = match kind {
                1 => (balance - paid, paid),
                2 => (balance, 0),
                _ => (0, 0),
            };
            guests.returns("settle", (balance, requested, kind), expected);
        }
    }
}

#[test]
fn implicit_status_codes_follow_the_previous_discriminant() {
    let guests = Pair::new("tickets");
    guests.returns("status", (false, false), 0u32);
    guests.returns("status", (false, true), 0u32);
    guests.returns("status", (true, false), 7u32);
    guests.returns("status", (true, true), 8u32);
}
