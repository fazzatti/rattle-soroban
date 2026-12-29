#![no_std]
use soroban_sdk::{
    contract, contracterror, contractimpl, symbol_short, Address, Env, MuxedAddress, String, Symbol,
};
use soroban_token_sdk::{
    events,
    metadata::{Metadata, TokenMetadata},
    TokenUtils,
};

const META: Symbol = symbol_short!("METADATA");
const DISPLAY: u32 = 12 / 2;
const MAX_DECIMALS: u32 = DISPLAY * 3;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum SetupError {
    Invalid = 1,
}

#[contract]
pub struct Sample;

// Test the SDK formats in isolation. There is no token ledger in this guest.
#[contractimpl]
impl Sample {
    pub fn __constructor(e: Env) -> Result<(), SetupError> {
        let data = TokenMetadata {
            decimal: DISPLAY,
            name: String::from_str(&e, "Carbon Units"),
            symbol: String::from_str(&e, "UNIT"),
        };
        if data.decimal > MAX_DECIMALS {
            return Err(SetupError::Invalid);
        }
        TokenUtils::new(&e).metadata().set_metadata(&data);
        Ok(())
    }

    pub fn details(e: Env) -> (String, String, u32) {
        assert!(e.storage().instance().has::<Symbol>(&META));
        let meta = Metadata::new(&e).get_metadata();
        (meta.name, meta.symbol, meta.decimal)
    }

    pub fn format(e: Env, old: u32, next: u32) -> u32 {
        let store = TokenUtils::new(&e).metadata();
        let previous = store.get_metadata();
        assert_eq!(previous.decimal, old, "old scale {old} has changed");
        assert!(next <= MAX_DECIMALS, "cannot display {} decimals", next);
        let data = TokenMetadata {
            decimal: next,
            ..previous
        };
        store.set_metadata(&data);
        data.decimal
    }

    pub fn amounts(e: Env, from: Address, to: Address, amount: i128) {
        events::MintWithAmountOnly {
            to: to.clone(),
            amount,
        }
        .publish(&e);
        events::TransferWithAmountOnly {
            from: from.clone(),
            to,
            amount,
        }
        .publish(&e);
        events::Burn {
            from: from.clone(),
            amount,
        }
        .publish(&e);
        events::Clawback { from, amount }.publish(&e);
    }

    pub fn routed(e: Env, from: Address, recipient: MuxedAddress, amount: i128) {
        let to = recipient.address();
        let to_muxed_id = recipient.id();
        events::Mint {
            to: to.clone(),
            to_muxed_id,
            amount,
        }
        .publish(&e);
        events::Transfer {
            from,
            to,
            to_muxed_id,
            amount,
        }
        .publish(&e);
    }

    pub fn approval(e: Env, from: Address, spender: Address, amount: i128, live_until_ledger: u32) {
        events::Approve {
            from,
            spender,
            amount,
            live_until_ledger,
        }
        .publish(&e);
    }
}
