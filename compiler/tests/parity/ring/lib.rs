#![no_std]
extern crate alloc;
use alloc::collections::VecDeque;
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Ring;

#[contractimpl]
impl Ring {
    pub fn roll(ticket: u32, steps: u32) -> (u32, u32, u32, u32) {
        let mut turns = VecDeque::from([ticket, 2, 3, 4, 5]);
        turns.rotate_left((steps % 6) as usize);
        let (head, tail) = turns.as_slices();
        let split = head.len() as u32;
        let gap = tail.len() as u32;
        let first = *turns.front().unwrap();
        let last = *turns.back().unwrap();
        (first, last, split, gap)
    }

    pub fn admit(ticket: u32, tip: u32) -> (u32, u32, u32, u32) {
        let mut queue = VecDeque::with_capacity(4);
        queue.push_back(ticket);
        queue.push_back(tip);
        queue.push_front(1);
        let (urgent, ordinary) = queue.as_mut_slices();
        urgent[0] = urgent[0].wrapping_add(ticket);
        ordinary[1] = ordinary[1].wrapping_add(1);
        let start = queue.pop_front().unwrap();
        let end = queue.pop_back().unwrap();
        (start, end, queue.len() as u32, queue.capacity() as u32)
    }

    pub fn expand(steps: u32, extra: u32) -> (u32, u32, u32, u32) {
        let mut slots = VecDeque::from([1u32, 2, 3, 4, 5]);
        slots.rotate_right((steps % 6) as usize);
        slots.reserve_exact((extra % 4) as usize);
        let (head, tail) = slots.as_slices();
        let left = head.len() as u32;
        let right = tail.len() as u32;
        let first = slots.make_contiguous()[0];
        (left, right, first, slots.capacity() as u32)
    }

    pub fn normalize(steps: u32, limit: u32) -> (u32, u32, u32, u32) {
        let mut queue = VecDeque::from([1u32, 2, 3, 4, 5]);
        queue.rotate_left((steps % 6) as usize);
        queue.truncate((limit % 6) as usize);
        queue.shrink_to_fit();
        let (head, tail) = queue.as_slices();
        (
            head.len() as u32,
            tail.len() as u32,
            queue.capacity() as u32,
            queue.get(1).copied().unwrap_or(0),
        )
    }

    pub fn reorder(steps: u32, index: u32) -> (Option<u32>, Option<u32>, Option<u32>, u32) {
        let mut queue = VecDeque::from([1u32, 2, 3, 4, 5]);
        queue.rotate_left((steps % 6) as usize);
        let first = queue.remove((index % 7) as usize);
        let next = queue.swap_remove_front(1);
        let last = queue.swap_remove_back(0);
        (first, next, last, queue[0])
    }

    pub fn audit(id: u32, fee: u32) -> (u32, u32, bool, u32) {
        let mut queue = VecDeque::new();
        *queue.push_back_mut(4u32) += 1;
        *queue.push_front_mut(1) += 1;
        *queue.insert_mut(1, 3) += 1;
        queue.insert(2, id);
        let waived = queue.pop_front_if(|v| *v < fee).is_some();
        let last = queue.pop_back_if(|v| *v == 5).unwrap();
        let length = queue.len() as u32;
        let first = *queue.front().unwrap();
        queue.clear();
        (first, last, waived && queue.is_empty(), length)
    }

    pub fn adjust(id: u32, amount: u32) -> (u32, u32, u32) {
        let mut fees = VecDeque::from([id, 0, amount]);
        *fees.get_mut(1).unwrap() = id.wrapping_add(amount);
        *fees.front_mut().unwrap() ^= 1;
        *fees.back_mut().unwrap() ^= 2;
        fees.swap(0, 2);
        (fees[0], fees[1], fees[2])
    }

    pub fn book(count: u32) -> (u32, bool, bool, u32) {
        let mut q = VecDeque::from([1u32, 2]);
        q.reserve((count % 5) as usize);
        let peak = q.capacity();
        let extra = if count == u32::MAX {
            usize::MAX
        } else {
            (count % 7) as usize
        };
        let ok = q.try_reserve(extra).is_ok();
        let exact = q.try_reserve_exact(extra.saturating_add(2)).is_ok();
        q.shrink_to(3);
        (peak as u32, ok, exact, q.capacity() as u32)
    }

    pub fn quote(a: u32, b: u32) -> (u32, u32) {
        let mut charges = VecDeque::from([a, b, 2]);
        let mut fee = 0u32;
        for x in charges.iter_mut().rev() {
            fee = fee.wrapping_add(*x);
            *x = fee;
        }
        let mut trace = 0u32;
        for x in charges.iter() {
            trace = trace.wrapping_mul(31).wrapping_add(*x);
        }
        (fee, trace)
    }

    pub fn select(index: u32, amount: u32) -> (u32, u32) {
        let mut seats = VecDeque::from([1u32, 2, 3]);
        seats.rotate_left(2);
        let start = (index % 4) as usize;
        for x in seats.range_mut(start..) {
            *x = x.wrapping_add(amount);
        }
        let mut sum = 0u32;
        for &seat in seats.range(..start) {
            sum = sum.wrapping_add(seat);
        }
        (sum, seats[2])
    }

    pub fn withdraw(id: u32, cut: u32) -> (u32, u32, bool) {
        let mut queue = VecDeque::from([1u32, 2, 3, 4]);
        let start = (cut % 3) as usize;
        let removed = queue
            .drain(start..start + 2)
            .collect::<alloc::vec::Vec<_>>();
        let live = queue.contains(&id);
        (removed[0], removed[1], live)
    }

    pub fn transfer(ticket: u32, cutoff: u32) -> (u32, u32, bool, u32) {
        let mut q = VecDeque::from([ticket, 2, 3, 4]);
        let mut late = q.split_off((cutoff % 5) as usize);
        late.push_front(5);
        q.append(&mut late);
        (q[0], q[4], late.is_empty(), q.capacity() as u32)
    }

    pub fn settle(a: u32, b: u32) -> (u32, u32, u32) {
        let mut fees = VecDeque::from([a, b, 2]);
        fees.retain(|fee| *fee != 0);
        fees.retain_mut(|fee| {
            *fee = fee.wrapping_add(1);
            *fee != 1
        });
        (fees[0], fees.len() as u32, fees.capacity() as u32)
    }

    pub fn replenish(amount: u32) -> (u32, u32, u32) {
        let mut entries = VecDeque::from([amount]);
        entries.resize(2, 7);
        let mut last = amount;
        entries.resize_with(4, || {
            last = last.wrapping_add(1);
            last
        });
        (entries[1], entries[3], entries.capacity() as u32)
    }

    pub fn locate(ticket: u32) -> (bool, u32, u32) {
        let mut ids = VecDeque::from([3u32, 3, 7, 1, 2, 3]);
        ids.rotate_right(3);
        let answer = ids.binary_search(&ticket);
        let mut trace = 0u32;
        let found = ids.binary_search_by(|n| {
            trace = trace * 10 + *n;
            n.cmp(&ticket)
        });
        let index = match found {
            Ok(i) => i,
            Err(i) => i,
        };
        (answer.is_ok(), index as u32, trace)
    }

    pub fn threshold(score: u32) -> (bool, u32, u32) {
        let mut scores = VecDeque::from([3u32, 3, 7, 1, 2, 3]);
        scores.rotate_right(3);
        let key = scores.binary_search_by_key(&score, |n| *n);
        let bound = scores.partition_point(|&n| n < score);
        let index = match key {
            Ok(i) => i,
            Err(i) => i,
        };
        (key.is_ok(), index as u32, bound as u32)
    }
}
