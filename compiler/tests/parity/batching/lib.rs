#![no_std]
extern crate alloc;
use alloc::{vec, vec::Vec as Buffer};
use soroban_sdk::{contract, contractimpl, Bytes, Env};

#[contract]
pub struct Batching;

#[contractimpl]
impl Batching {
    pub fn labels(e: Env, count: u32) -> Bytes {
        assert!(count <= 5);
        let mut labels = vec![7u8, 8];
        let mut serial = 10u8;
        labels.resize_with(count as usize, || {
            serial += 1;
            serial
        });
        labels.resize(3, 9);
        labels.extend_from_within(1..=2);
        Bytes::from_slice(&e, &labels)
    }

    pub fn compact(e: Env, seed: u32) -> (Bytes, u32) {
        let mut jobs = vec![seed as u8, 2, 2, 3, (seed % 5) as u8];
        jobs.retain(|&n| n != 3);
        jobs.retain_mut(|n| {
            *n = n.wrapping_add(1);
            *n % 2 == 1
        });
        jobs.dedup();
        let removed = jobs.pop_if(|n| {
            *n = n.wrapping_add(1);
            *n > 4
        });
        (Bytes::from_slice(&e, &jobs), removed.unwrap_or(0) as u32)
    }

    pub fn runs(e: Env, a: u32, b: u32) -> Bytes {
        let mut codes = vec![a as u8, b as u8, 11u8, 12];
        codes.dedup_by_key(|n| *n / 10);
        codes.dedup_by(|next, previous| {
            let same = *next % 2 == *previous % 2;
            if same {
                *previous = previous.wrapping_add(*next);
            }
            same
        });
        Bytes::from_slice(&e, &codes)
    }

    pub fn amend(e: Env, at: u32, code: u32) -> Bytes {
        let mut jobs = Buffer::from([5u8, 8]);
        let tail = jobs.push_mut(code as u8);
        *tail = tail.wrapping_add(2);
        *jobs.insert_mut(at as usize, 9) += 1;
        let s = jobs.as_mut_slice();
        s.swap(0, 1);
        Bytes::from_slice(&e, &jobs)
    }

    pub fn queue(e: Env, start: u32, end: u32) -> (Bytes, Bytes, Bytes, Bytes) {
        let mut jobs = vec![1u8, 2, 3, 4, 5];
        let replaced = jobs
            .splice(start as usize..end as usize, [7u8, 8])
            .collect::<Buffer<_>>();
        let removed = jobs.drain(..1).collect::<Buffer<_>>();
        let selected = jobs
            .extract_if(.., |n| {
                *n += 10;
                *n % 2 == 0
            })
            .collect::<Buffer<_>>();
        (
            Bytes::from_slice(&e, &jobs),
            Bytes::from_slice(&e, &replaced),
            Bytes::from_slice(&e, &removed),
            Bytes::from_slice(&e, &selected),
        )
    }

    pub fn rows(e: Env, first: u32) -> Bytes {
        let rows = Buffer::from([[first as u8, 255], [1, 3]]);
        let output = rows.into_flattened();
        Bytes::from_slice(&e, &output)
    }
}
