#![no_std]
use soroban_sdk::{contract, contractimpl, Address, Env, Error, Symbol, Val, Vec};

#[contract]
pub struct Relay;

#[contractimpl]
impl Relay {
    pub fn relay(e: Env, target: Address, method: Symbol, args: Vec<Val>) -> Val {
        e.invoke_contract::<Val>(&target, &method, args)
    }

    pub fn typed(e: Env, target: Address, method: Symbol, args: Vec<Val>) -> u32 {
        Env::invoke_contract::<u32>(&e, &target, &method, args)
    }

    pub fn attempted(e: Env, target: Address, method: Symbol, args: Vec<Val>) -> bool {
        e.try_invoke_contract::<u32, Error>(&target, &method, args)
            .is_ok()
    }

    pub fn classify(e: Env, target: Address, method: Symbol, args: Vec<Val>) -> u32 {
        let call = Env::try_invoke_contract::<u32, Error>(&e, &target, &method, args);
        match call {
            Ok(converted) => converted.unwrap_or(11),
            Err(_) => 12,
        }
    }
}
