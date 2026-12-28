#![no_std]
extern crate alloc;

use alloy_sol_types::{sol, SolValue};
use soroban_sdk::{contract, contracterror, contractimpl, Bytes, Env, U256};

sol! {
    struct Quote {
        bytes32 sender;
        uint256 available;
        bytes32 receiver;
        uint256 previous;
        uint256 amount;
    }
    struct Preview {
        bytes32 receiver;
        uint256 credit;
        bytes32 sender;
        uint256 remaining;
    }
    struct Word {
        uint256 n;
    }
}

#[contracterror]
#[repr(u32)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum PacketError {
    Incomplete = 1,
    Oversized = 2,
}

#[contract]
pub struct Wallet;

#[contractimpl]
impl Wallet {
    // This preview uses modular arithmetic and never moves funds.
    pub fn preview(e: &Env, input: Bytes) -> Result<Bytes, PacketError> {
        if input.len() > 192 {
            return Err(PacketError::Oversized);
        }
        let mut buffer = [0u8; 193];
        let end = input.len() as usize + 1;
        input.copy_into_slice(&mut buffer[1..end]);
        let q = Quote::abi_decode(&buffer[1..end]).map_err(|_| PacketError::Incomplete)?;
        let response = Preview {
            sender: q.sender,
            remaining: q.available - q.amount,
            receiver: q.receiver,
            credit: q.previous + q.amount,
        };
        Ok(Bytes::from_slice(e, &response.abi_encode()))
    }

    pub fn arithmetic(e: &Env, x: U256, y: U256) -> (U256, U256) {
        let mut bytes = [0u8; 32];
        x.to_be_bytes().copy_into_slice(&mut bytes);
        let first = Word::abi_decode(&bytes).unwrap();
        y.to_be_bytes().copy_into_slice(&mut bytes);
        let second = Word::abi_decode(&bytes).unwrap();
        let sum = Word {
            n: first.n + second.n,
        };
        let diff = Word {
            n: first.n - second.n,
        };
        (
            U256::from_be_bytes(e, &Bytes::from_slice(e, &sum.abi_encode())),
            U256::from_be_bytes(e, &Bytes::from_slice(e, &diff.abi_encode())),
        )
    }
}
