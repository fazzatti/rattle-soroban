use super::Pair;
use std::collections::VecDeque;

#[test]
fn queue_rotation_and_order_remain_observable_after_a_cancel() {
    let p = Pair::new("ring");
    for (ticket, steps) in [
        (0u32, 0u32),
        (1, 1),
        (2, 2),
        (3, 3),
        (4, 4),
        (5, 5),
        (u32::MAX, u32::MAX),
    ] {
        let mut turns = VecDeque::from([ticket, 2, 3, 4, 5]);
        turns.rotate_left((steps % 6) as usize);
        let (a, b) = turns.as_slices();
        p.returns(
            "roll",
            (ticket, steps),
            (
                *turns.front().unwrap(),
                *turns.back().unwrap(),
                a.len() as u32,
                b.len() as u32,
            ),
        );
        for index in [0u32, 1, 2, 4, 5, 6] {
            let mut queue = VecDeque::from([1u32, 2, 3, 4, 5]);
            queue.rotate_left((steps % 6) as usize);
            let first = queue.remove(index as usize);
            let next = queue.swap_remove_front(1);
            let last = queue.swap_remove_back(0);
            p.returns("reorder", (steps, index), (first, next, last, queue[0]));
        }
    }
}

#[test]
fn expansion_and_shrinking_preserve_exact_physical_slice_lengths() {
    let p = Pair::new("ring");
    for steps in 0u32..=5 {
        for extra in 0u32..=3 {
            let mut q = VecDeque::from([1u32, 2, 3, 4, 5]);
            q.rotate_right(steps as usize);
            q.reserve_exact(extra as usize);
            let (head, tail) = q.as_slices();
            p.returns(
                "expand",
                (steps, extra),
                (
                    head.len() as u32,
                    tail.len() as u32,
                    q[0],
                    q.capacity() as u32,
                ),
            );
        }
        for limit in 0u32..=5 {
            let mut q = VecDeque::from([1u32, 2, 3, 4, 5]);
            q.rotate_left(steps as usize);
            q.truncate(limit as usize);
            q.shrink_to_fit();
            let (head, tail) = q.as_slices();
            p.returns(
                "normalize",
                (steps, limit),
                (
                    head.len() as u32,
                    tail.len() as u32,
                    q.capacity() as u32,
                    q.get(1).copied().unwrap_or(0),
                ),
            );
        }
    }
}

#[test]
fn front_and_back_guards_keep_independent_updates() {
    let p = Pair::new("ring");
    for (ticket, fee) in [(0u32, 0u32), (1, 2), (2, 3), (u32::MAX, u32::MAX)] {
        p.returns(
            "admit",
            (ticket, fee),
            (ticket.wrapping_add(1), fee.wrapping_add(1), 1u32, 4u32),
        );
        let waive = fee > 2;
        p.returns(
            "audit",
            (ticket, fee),
            (
                if waive { 4u32 } else { 2u32 },
                5u32,
                waive,
                if waive { 2u32 } else { 3u32 },
            ),
        );
    }
}

#[test]
fn fees_and_reservations_preserve_order_on_extreme_inputs() {
    let p = Pair::new("ring");
    for (a, b) in [(0u32, 0u32), (1, 3), (2, 0), (5, 6), (u32::MAX, u32::MAX)] {
        p.returns("adjust", (a, b), (b ^ 2, a.wrapping_add(b), a ^ 1));
        let mut q = VecDeque::from([1u32, 2]);
        q.reserve((a % 5) as usize);
        let peak = q.capacity();
        let extra = if a == u32::MAX {
            usize::MAX
        } else {
            (a % 7) as usize
        };
        let ok = q.try_reserve(extra).is_ok();
        let exact = q.try_reserve_exact(extra.saturating_add(2)).is_ok();
        q.shrink_to(3);
        p.returns("book", (a,), (peak as u32, ok, exact, q.capacity() as u32));
        let fee = a.wrapping_add(b).wrapping_add(2);
        let trace = [fee, b.wrapping_add(2), 2]
            .into_iter()
            .fold(0u32, |acc, v| acc.wrapping_mul(31).wrapping_add(v));
        p.returns("quote", (a, b), (fee, trace));
        let fees = [a, b, 2]
            .into_iter()
            .filter(|v| *v != 0)
            .map(|v| v.wrapping_add(1))
            .collect::<Vec<_>>();
        p.returns("settle", (a, b), (fees[0], fees.len() as u32, 3u32));
        p.returns("replenish", (a,), (7u32, a.wrapping_add(2), 4u32));
    }
}

#[test]
fn ranges_and_drains_follow_logical_order_when_wrapped() {
    let p = Pair::new("ring");
    for cut in 0u32..=5 {
        for id in [0u32, 1, 2, 3, 4, u32::MAX] {
            let start = (cut % 4) as usize;
            let mut seats = [3u32, 1, 2];
            for v in &mut seats[start..] {
                *v = v.wrapping_add(id);
            }
            p.returns(
                "select",
                (cut, id),
                (seats[..start].iter().sum::<u32>(), seats[2]),
            );
            let mut queue = VecDeque::from([1u32, 2, 3, 4]);
            let start = (cut % 3) as usize;
            let removed = queue.drain(start..start + 2).collect::<Vec<_>>();
            p.returns(
                "withdraw",
                (id, cut),
                (removed[0], removed[1], queue.contains(&id)),
            );
            let mut queue = VecDeque::from([id, 2, 3, 4]);
            let mut late = queue.split_off((cut % 5) as usize);
            late.push_front(5);
            queue.append(&mut late);
            p.returns(
                "transfer",
                (id, cut),
                (queue[0], queue[4], late.is_empty(), queue.capacity() as u32),
            );
        }
    }
}

#[test]
fn duplicate_search_uses_the_same_candidate_schedule_as_rust() {
    let p = Pair::new("ring");
    for ticket in [0u32, 1, 2, 3, 4, 7, 8, u32::MAX] {
        let mut ids = VecDeque::from([3u32, 3, 7, 1, 2, 3]);
        ids.rotate_right(3);
        let mut trace = 0u32;
        let result = ids.binary_search_by(|n| {
            trace = trace * 10 + *n;
            n.cmp(&ticket)
        });
        let index = result.unwrap_or_else(|i| i) as u32;
        p.returns("locate", (ticket,), (result.is_ok(), index, trace));
        let bound = ids.partition_point(|n| *n < ticket);
        p.returns(
            "threshold",
            (ticket,),
            (result.is_ok(), index, bound as u32),
        );
    }
}
