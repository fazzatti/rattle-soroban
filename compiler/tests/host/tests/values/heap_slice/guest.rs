extern crate alloc;
use alloc::vec::Vec as Buffer;
use soroban_sdk::{contract, contractimpl, Env, Vec};

#[contract]
pub struct BorrowedIds;

#[contractimpl]
impl BorrowedIds {
    pub fn observe(e: Env, n: u32, keep: bool) -> (bool, bool, bool, u32, Vec<u32>) {
        let mut buffer = Buffer::<u32>::new();
        if keep {
            buffer.push(n);
            buffer.push(7);
        }
        let mut visits = 0u32;
        let mut ids = Vec::from_array(&e, [1u32]);
        let before = ids.to_val();
        ids.extend_from_slice(&[]);
        let empty = before.shallow_eq(&ids.to_val());
        ids.extend_from_slice(
            &[{
                visits += 1;
                n
            }; 0],
        );
        let repeated = before.shallow_eq(&ids.to_val());
        ids.extend_from_slice(&{
            visits += 1;
            buffer
        });
        (
            empty,
            repeated,
            before.shallow_eq(&ids.to_val()),
            visits,
            ids,
        )
    }

    pub fn collect_ids(e: Env, n: u32, keep: bool) -> (Vec<u32>, Vec<u32>, u32) {
        let mut buffer = Buffer::<u32>::new();
        if keep {
            buffer.push(n);
            buffer.push(2);
        }
        let mut ids = Vec::from_slice(&e, &buffer);
        let first = ids.clone();
        let source = &buffer;
        ids.extend_from_slice(source);
        buffer.push(7);
        let mut visits = 0u32;
        ids.extend_from_slice(&{
            visits += 1;
            buffer
        });
        (first, ids, visits)
    }
}
