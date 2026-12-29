#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype};

#[contracttype]
#[derive(Clone)]
pub enum Choice {
    Cash(u32),
    Credit(u32),
    Limit(u32, u32),
    Decline,
}

#[contract]
pub struct Patterns;

#[contractimpl]
impl Patterns {
    pub fn bracket(amount: i64) -> i32 {
        match amount {
            i64::MIN => -2,
            -9223372036854775807..=-1 => -1,
            0 => 0,
            1..100 => 1,
            100.. => 2,
        }
    }

    pub fn quote(choice: Choice, cap: u32) -> Option<u32> {
        match choice {
            Choice::Cash(n) | Choice::Credit(n) if n <= cap => Some(n),
            Choice::Limit(n @ 1..=999, 1 | 2) if n <= cap => Some(n),
            _ => None,
        }
    }

    pub fn allowed(a: u32, b: u32) -> bool {
        matches!((a, b), (0, 0) | (1..=9, 1..=9) if a <= b)
    }

    pub fn retry(n: u32) -> (u32, u32) {
        let mut attempts = 0u32;
        let cost = match n {
            x @ 0..=5 | x @ 3..=7
                if {
                    attempts += 1;
                    attempts > 1
                } =>
            {
                x
            }
            _ => 0u32,
        };
        (attempts, cost)
    }

    pub fn chain(notice: Option<u32>, step: u32) -> u32 {
        let x = 7u32;
        if let Some(x) = notice
            && x != 0
            && let Some(n) = x.checked_add(step)
        {
            n
        } else {
            x
        }
    }

    pub fn consume(n: u32) -> u32 {
        let mut value = Some(n.min(6));
        let mut sum = 0u32;
        while let Some(v) = value
            && v > 0
        {
            value = v.checked_sub(1);
            let Some(next) = v.checked_sub(2) else {
                continue;
            };
            sum += next;
        }
        sum
    }

    pub fn ends(a: u32, b: u32, c: u32) -> Option<u32> {
        match [a, b, c] {
            [x, .., 1] | [1, .., x] => Some(x),
            [0, mid, 0] if mid != 0 => Some(mid),
            _ => None,
        }
    }
}
