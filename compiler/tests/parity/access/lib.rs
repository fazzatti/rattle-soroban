#![no_std]
use soroban_sdk::{
    contract, contractevent, contractimpl, symbol_short, vec, Address, Env, IntoVal, Symbol,
};

const TOTAL: Symbol = symbol_short!("TOTAL");

#[contractevent]
pub struct Accepted {
    #[topic]
    pub owner: Address,
    pub units: u32,
}

#[contract]
pub struct Access;

#[contractimpl]
impl Access {
    pub fn store(e: Env, owner: Address, units: u32) {
        owner.require_auth();
        e.storage().instance().set(&TOTAL, &units);
        e.events()
            .publish_event::<Accepted>(&Accepted { owner, units });
    }

    pub fn authorize(e: Env, owner: Address, units: u32, memo: Symbol) {
        owner.require_auth_for_args(vec![&e, units.into_val(&e)]);
        e.logs().add("memo", &[memo.to_val()]);
        e.storage().instance().set(&TOTAL, &units);
    }

    pub fn read(e: Env) -> Option<u32> {
        e.storage().instance().get(&TOTAL)
    }

    pub fn cancel(e: Env, owner: Address, units: u32, abort: bool) {
        owner.require_auth();
        e.storage().instance().set(&TOTAL, &units);
        Accepted { units, owner }.publish(&e);
        assert!(!abort);
    }

    pub fn sign_pair(e: Env, owner: Address, first: i128, second: i128) {
        let signed = (first, second);
        owner.require_auth_for_args(signed.into_val(&e));
    }
}
