#![no_std]
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contractmeta, contracttype,
    panic_with_error, symbol_short, Env, Symbol,
};

contractmeta!(key = "description", val = "Ledger credits");
contractmeta!(key = "asset", val = "Units");

pub type Credit = Units;
type Units = u32;
const TOTAL: Symbol = symbol_short!("TOTAL");

#[contracttype]
pub struct Receipt {
    pub total: Credit,
    pub ledger: u32,
}

#[contracttype]
pub struct Draft {
    pub name: Symbol,
}

#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum Error {
    Limit = 7,
}

#[contractevent]
pub struct Credited {
    pub units: Credit,
}

#[contractevent]
pub struct Cancelled {
    pub id: u32,
}

#[contract]
pub struct Journal;

#[contractimpl]
impl Journal {
    /// Records a credit in the current ledger.
    pub fn credit(env: Env, units: Credit) -> Receipt {
        if units > 50 {
            panic_with_error!(&env, Error::Limit);
        }
        let total: Credit = env.storage().instance().get(&TOTAL).unwrap_or(0) + units;
        env.storage().instance().set(&TOTAL, &total);
        Credited { units }.publish(&env);
        Receipt {
            total,
            ledger: env.ledger().sequence(),
        }
    }

    pub fn read(env: Env) -> Credit {
        env.storage()
            .instance()
            .get::<_, Credit>(&TOTAL)
            .unwrap_or(0)
    }
}
