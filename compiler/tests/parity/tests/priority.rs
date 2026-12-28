use super::Pair;
use std::collections::BinaryHeap;

#[test]
fn priority_updates_repair_the_observable_heap_order() {
    let p = Pair::new("priority");
    for (a, b) in [
        (0u32, 0u32),
        (7, 9),
        (3, 3),
        (4, 2),
        (8, 0),
        (u32::MAX, 1),
        (0, u32::MAX),
    ] {
        p.returns("dispatch", (a, b), (a.max(b), a.min(b), true));
        p.returns("settle", (a, b), (a.max(b), a.min(b), true));
        for c in [0u32, 1, 3, 4, 7, u32::MAX] {
            let mut jobs = BinaryHeap::from([a, b, 4]);
            *jobs.peek_mut().unwrap() = c;
            let layout = jobs.as_slice();
            p.returns("reticket", (a, b, c), (layout[0], layout[1], layout[2]));
            let mut first = BinaryHeap::from([a]);
            first.append(&mut BinaryHeap::from([b, c]));
            let merged = first.into_vec();
            p.returns("merge", (a, b, c), (merged[0], merged[1], merged[2], 0u32));
        }
    }
}

#[test]
fn ranked_signed_bids_and_filtered_cash_flows() {
    let p = Pair::new("priority");
    for (a, b, c) in [
        (0i32, 0, 0),
        (3, -2, 5),
        (7, 5, 4),
        (-1, 8, 8),
        (8, 8, -1),
        (i32::MAX, 0, i32::MIN),
    ] {
        let mut order = [a, b, c];
        order.sort_unstable();
        p.returns("ranked", (a, b, c), (order[0], order[1], order[2]));
    }
    for (a, b) in [(0u32, 0u32), (12, 7), (2, 3), (4, 4), (u32::MAX, 8)] {
        for limit in [0u32, 2, 3, 4, 7, 10, 15, u32::MAX] {
            let accepted = [a, b]
                .into_iter()
                .filter(|v| *v >= limit)
                .collect::<Vec<_>>();
            p.returns(
                "eligible",
                (a, b, limit),
                (
                    accepted.len() as u32,
                    accepted.into_iter().fold(0u32, u32::wrapping_add),
                ),
            );
        }
    }
}

#[test]
fn allocation_limits_are_the_wasm32_limits() {
    let p = Pair::new("priority");
    for extra in 0u32..18 {
        p.returns("reserve", (extra,), ((extra % 9).max(6), 5u32, true, true));
    }
}
