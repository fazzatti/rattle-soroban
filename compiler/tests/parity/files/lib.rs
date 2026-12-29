#![no_std]
use soroban_sdk::{contract, contractfile, contractimpl, Address, Bytes, Env, IntoVal, Val, Vec};

mod rates {
    soroban_sdk::contractimport!(
        file = "rates.wasm",
        sha256 = "a1423e75eff8f2ab5c019b660427fb111ed91d6e39329c86edea56290c1d0086"
    );
}
use rates::{Args, Client, Quote};

const CODE: &[u8] = contractfile!(
    file = "rates.wasm",
    sha256 = "a1423e75eff8f2ab5c019b660427fb111ed91d6e39329c86edea56290c1d0086"
);

#[contract]
pub struct Inspector;

#[contractimpl]
impl Inspector {
    pub fn code(e: Env) -> (Bytes, bool) {
        let code = Bytes::from_slice(&e, CODE);
        let imported = Bytes::from_slice(&e, rates::WASM);
        (code.clone(), code == imported)
    }

    pub fn args(e: Env, n: u32) -> Vec<Val> {
        Args::quote(&n).into_val(&e)
    }

    pub fn lookup(e: Env, target: Address, n: u32) -> Quote {
        Client::new(&e, &target).quote(&n)
    }
}
