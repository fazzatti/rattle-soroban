#![no_std]

use soroban_sdk::{contract, contractimpl, vec, Address, BytesN, ContractExecutable, Env, Vec};

// One entry per week. ConstructorArgs permits 13 fields even though a
// single tuple in the public contract specification is limited to 12.
#[contract]
pub struct Quarter;

#[contractimpl]
impl Quarter {
    pub fn __constructor(
        env: Env,
        w1: u32,
        w2: u32,
        w3: u32,
        w4: u32,
        w5: u32,
        w6: u32,
        w7: u32,
        w8: u32,
        w9: u32,
        w10: u32,
        w11: u32,
        w12: u32,
        w13: u32,
    ) {
        let weeks = vec![&env, w1, w2, w3, w4, w5, w6, w7, w8, w9, w10, w11, w12, w13];
        env.storage().instance().set(&1u32, &weeks);
    }

    pub fn weeks(env: Env) -> Vec<u32> {
        env.storage().instance().get(&1u32).unwrap()
    }

    pub fn install(
        env: Env,
        code: BytesN<32>,
        salt: BytesN<32>,
        first: u32,
        last: u32,
        reverse: bool,
    ) -> Address {
        let target = env.deployer().with_current_contract(salt);
        if reverse {
            let args = (
                last, 37u32, 31u32, 29u32, 23u32, 19u32, 17u32, 13u32, 11u32, 7u32, 5u32, 3u32,
                first,
            );
            target.deploy_contract(ContractExecutable::Wasm(code), args)
        } else {
            target.deploy_contract(
                ContractExecutable::Wasm(code),
                (
                    first, 3u32, 5u32, 7u32, 11u32, 13u32, 17u32, 19u32, 23u32, 29u32, 31u32,
                    37u32, last,
                ),
            )
        }
    }
}
