#![no_std]
//! Fixed SDK companion for measuring account callbacks. Both ledgers
//! execute the same code and the same two signature checks.

use soroban_sdk::{
    auth::{Context, CustomAccountInterface},
    contract, contracterror, contractimpl, contracttype,
    crypto::Hash,
    panic_with_error, symbol_short, Bytes, BytesN, Env, Vec,
};

#[contracttype]
pub struct Signatures {
    pub first: BytesN<64>,
    pub second: BytesN<64>,
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Failure {
    SameKey = 1,
    NoContext = 2,
}

#[contract]
pub struct Delegate;

#[contractimpl]
impl Delegate {
    pub fn __constructor(e: Env, first: BytesN<32>, second: BytesN<32>) {
        if first == second {
            panic_with_error!(&e, Failure::SameKey);
        }
        let store = e.storage().instance();
        store.set(&symbol_short!("First"), &first);
        store.set(&symbol_short!("Second"), &second);
    }
}

#[contractimpl]
impl CustomAccountInterface for Delegate {
    type Signature = Signatures;
    type Error = Failure;

    fn __check_auth(
        e: Env,
        payload: Hash<32>,
        signatures: Signatures,
        contexts: Vec<Context>,
    ) -> Result<(), Failure> {
        if contexts.is_empty() {
            return Err(Failure::NoContext);
        }
        let store = e.storage().instance();
        let first = store.get(&symbol_short!("First")).unwrap();
        let second = store.get(&symbol_short!("Second")).unwrap();
        let message: Bytes = payload.into();
        e.crypto()
            .ed25519_verify(&first, &message, &signatures.first);
        e.crypto()
            .ed25519_verify(&second, &message, &signatures.second);
        Ok(())
    }
}
