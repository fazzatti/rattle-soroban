use super::Pair;

#[test]
fn open_and_closed_limits_match_the_guest_even_on_singletons() {
    let p = Pair::new("windows");
    for (a, b) in [
        (0u32, 0u32),
        (3, 1),
        (2, 3),
        (0, 10),
        (u32::MAX - 1, u32::MAX),
        (u32::MAX, u32::MAX),
    ] {
        for x in [0, 1, a, b, 4, u32::MAX] {
            p.returns(
                "gates",
                (a, b, x),
                (a <= x && x < b, a <= x && x <= b, a >= b, a > b),
            );
            p.returns("cutoff", (b, x), (x >= b, x < b, x <= b));
        }
        p.returns("seats", (a, b), (a, b, a <= b, a < b));
    }
}

#[test]
fn a_failed_pull_retains_the_updated_ticket() {
    let p = Pair::new("windows");
    for (x, y) in [
        (0u32, 1u32),
        (1, 2),
        (2, 2),
        (3, 1),
        (7, 8),
        (u32::MAX, u32::MAX),
        (u32::MAX - 1, 0),
    ] {
        let a = x.saturating_add(1);
        for fee in [0, 1, 2, x, y, 10, u32::MAX] {
            let accepted = a <= fee;
            let approved = if accepted { a } else { 0 };
            let next = if accepted || a == y { y } else { 0 };
            p.returns(
                "reserve",
                (x, y, fee),
                (
                    x,
                    approved.wrapping_add(next),
                    if accepted { 1u32 } else { 2u32 },
                ),
            );
            let after = x.saturating_add(3);
            let receipt = if x >= fee {
                (x - fee, 0, 0)
            } else if after >= fee {
                (0, after - fee, 0)
            } else {
                (0, 0, after)
            };
            p.returns("fees", (x, fee), receipt);
        }
    }
}
