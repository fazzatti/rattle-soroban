use super::Pair;
use std::collections::LinkedList;

#[test]
fn route_and_revise_preserve_both_ends() {
    let p = Pair::new("handoff");
    for (a, b) in [
        (0u32, 0u32),
        (17, 5),
        (42, 42),
        (u32::MAX, 1),
        (1, u32::MAX),
    ] {
        p.returns("route", (a, b), (b, a.wrapping_add(1), a, true));
        p.returns("revise", (a, b), (b ^ 2, a ^ 5, 3u32));
        let total = a.wrapping_add(b);
        p.returns(
            "debit",
            (a, b),
            (total, total.wrapping_mul(31).wrapping_add(a)),
        );
    }
}

#[test]
fn every_split_keeps_both_lists_in_order() {
    let p = Pair::new("handoff");
    for ticket in [0u32, 7, u32::MAX] {
        for at in [0u32, 1, 2, 3, 4, u32::MAX] {
            let mut pending = LinkedList::from([ticket, 3, 7, 11]);
            let mut next = pending.split_off((at % 5) as usize);
            let carried = next.len() as u32;
            next.append(&mut pending);
            p.returns(
                "split",
                (ticket, at),
                (*next.front().unwrap(), *next.back().unwrap(), carried, 0u32),
            );
        }
    }
}

#[test]
fn withheld_invoices_preserve_receiver_order_and_boundary_values() {
    let p = Pair::new("handoff");
    for (a, b) in [(0u32, 0u32), (2, 3), (3, 2), (7, 7), (u32::MAX, 1)] {
        for limit in [0u32, 1, 2, 3, 7, u32::MAX] {
            let mut invoices = LinkedList::from([a, b]);
            let held = invoices
                .extract_if(|x| *x > limit)
                .collect::<LinkedList<_>>();
            p.returns(
                "hold",
                (a, b, limit),
                (
                    held.len() as u32,
                    held.front().copied().unwrap_or(0),
                    invoices.back().copied().unwrap_or(0),
                ),
            );
            p.returns("listed", (a, b, limit), a == limit || b == limit);
        }
    }
}
