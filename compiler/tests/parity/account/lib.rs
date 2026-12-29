#![no_std]
use soroban_sdk::{
    auth::{Context, CustomAccountInterface},
    contract, contracterror, contractimpl, symbol_short, Address, Env, Symbol, Vec,
};

const SIGNER: Symbol = symbol_short!("SIGNER");
const TARGET: Symbol = symbol_short!("TARGET");

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum AuthError {
    Denied = 1,
}

#[contract]
pub struct Account;

#[contractimpl]
impl Account {
    pub fn setup(e: Env, delegate: Address, target: Address) {
        let s = e.storage().instance();
        assert!(!s.has(&SIGNER));
        s.set(&SIGNER, &delegate);
        s.set(&TARGET, &target);
    }
}

#[contractimpl]
impl CustomAccountInterface for Account {
    type Signature = ();

    fn __check_auth(
        e: Env,
        payload: soroban_sdk::crypto::Hash<32>,
        signature: (),
        contexts: Vec<soroban_sdk::auth::Context>,
    ) -> Result<(), AuthError> {
        let s = e.storage().instance();
        let signer: Address = s.get(&SIGNER).unwrap();
        let target: Address = s.get(&TARGET).unwrap();
        let account = e.custom_account();
        let signers = account.get_delegated_signers();
        let _ = (payload, signature);
        if contexts.len() != 1 || signers.len() != 1 || signers.get_unchecked(0) != signer {
            return Err(AuthError::Denied);
        }
        let permitted = match contexts.first_unchecked() {
            Context::Contract(call) => {
                call.contract == target && call.fn_name == symbol_short!("store")
            }
            _ => false,
        };
        if !permitted {
            return Err(AuthError::Denied);
        }
        account.delegate_auth(&signer);
        Ok(())
    }

    type Error = AuthError;
}
