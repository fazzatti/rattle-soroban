use super::Pair;

#[test]
fn two_fees_share_state_and_the_read_only_rule_borrows_the_balance() {
    let guests = Pair::new("transforms");
    for balance in [0u32, 1, 17, u32::MAX] {
        for fee in [0u32, 1, 8, 9, u32::MAX] {
            guests.returns(
                "spend",
                (balance, fee),
                balance
                    .saturating_sub(fee)
                    .saturating_sub(fee.saturating_add(1)),
            );
            guests.returns("eligible", (balance, fee), balance >= fee);
        }
    }
}

#[test]
fn the_moved_quote_is_copied_before_the_preview() {
    let guests = Pair::new("transforms");
    for balance in [0u32, 9, u32::MAX - 2, u32::MAX - 1, u32::MAX] {
        let first = balance.saturating_add(1);
        let second = balance.saturating_add(2);
        guests.returns("snapshots", (balance,), (first, second, second));
    }
}
