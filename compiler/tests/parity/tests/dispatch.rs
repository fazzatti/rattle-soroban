use super::Pair;

#[test]
fn charge_uses_the_policy_for_each_balance() {
    let guests = Pair::new("dispatch");
    for start in [0u32, 2, 4, 15, u32::MAX] {
        for request in [0u32, 3, 7, u32::MAX] {
            guests.returns(
                "spend",
                (start, request),
                (
                    start.saturating_sub(request.min(10)),
                    start.saturating_sub(request.min(3)),
                ),
            );
        }
    }
}

#[test]
fn static_limits_and_qualified_borrows_match_rust() {
    let guests = Pair::new("dispatch");
    for start in [0u32, 3, 4, 10, u32::MAX] {
        guests.returns("limits", (start,), (start.min(10), start.min(3)));
    }
}
