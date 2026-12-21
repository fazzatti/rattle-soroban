#![no_std]
use soroban_sdk::{contract, contractevent, contractimpl, symbol_short, Address, Env, Symbol};

const COUNT: Symbol = symbol_short!("count");
const GUARDED: Symbol = symbol_short!("guarded");
const OWNER: Symbol = symbol_short!("owner");

#[contractevent(topics = ["Increment"], data_format = "single-value")]
struct Increment {
    value: u32,
}

#[contract]
pub struct Counter;

#[contractimpl]
impl Counter {
    pub fn get(env: Env) -> u32 {
        env.storage().instance().get(&COUNT).unwrap_or(0)
    }

    pub fn increment(env: Env) -> u32 {
        let storage = env.storage().instance();
        let count: u32 = storage.get(&COUNT).unwrap_or(0);
        let next = count + 1;
        storage.set(&COUNT, &next);
        next
    }

    pub fn __constructor(env: Env, owner: Address) {
        env.storage().instance().set(&OWNER, &owner);
    }

    pub fn restricted_get(env: Env) -> u32 {
        env.storage().instance().get(&GUARDED).unwrap_or(0)
    }

    pub fn restricted_increment(env: Env) -> u32 {
        let storage = env.storage().instance();
        let owner: Address = storage.get(&OWNER).unwrap();
        owner.require_auth();

        let current: u32 = storage.get(&GUARDED).unwrap_or(0);
        let next = current + 1;
        storage.set(&GUARDED, &next);
        Increment { value: next }.publish(&env);
        next
    }
}
