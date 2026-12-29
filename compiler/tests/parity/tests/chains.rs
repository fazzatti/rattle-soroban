use super::Pair;

#[test]
fn following_a_generic_box_edge_retains_the_selected_payload() {
    let guests = Pair::new("chains");
    for (first, second) in [(0u32, u32::MAX), (12, 3), (9, 9)] {
        guests.returns("follow", (first, second, false), first);
        guests.returns("follow", (first, second, true), second);
    }
}

#[test]
fn a_mutable_receiver_updates_the_boxed_owner() {
    let guests = Pair::new("chains");
    for (first, next) in [(u32::MAX, 0u32), (5, 7), (3, 3)] {
        guests.returns("revise", (first, next, false), first);
        guests.returns("revise", (first, next, true), next);
    }
}
