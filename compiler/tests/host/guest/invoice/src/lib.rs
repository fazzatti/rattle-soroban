#![no_std]
use soroban_sdk::{
    assert_with_error, contract, contracterror, contractevent, contractimpl, contracttype,
    symbol_short, token, Address, Env, Symbol,
};

#[contracttype]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Status {
    Open = 0,
    Paid = 1,
    Cancelled = 2,
    Expired = 3,
}

#[contracttype]
#[derive(Clone)]
pub struct Invoice {
    pub payer: Address,
    pub amount: i128,
    pub expiry: u64,
    pub status: Status,
}

const MERCHANT: Symbol = symbol_short!("Merchant");
const ASSET: Symbol = symbol_short!("Asset");

#[contracttype]
enum DataKey {
    Invoices(u64),
}

#[contracterror]
enum InvoiceError {
    Duplicate = 1,
    InvalidTerms = 2,
    Closed = 3,
    Expired = 4,
    Missing = 5,
}

#[contractevent(data_format = "vec")]
struct Created {
    #[topic]
    id: u64,
    #[topic]
    payer: Address,
    amount: i128,
    expiry: u64,
}

#[contractevent(data_format = "single-value")]
struct Paid {
    #[topic]
    id: u64,
    #[topic]
    payer: Address,
    amount: i128,
}

#[contractevent(data_format = "single-value")]
struct Cancelled {
    id: u64,
}

#[contract]
pub struct InvoiceBook;

#[contractimpl]
impl InvoiceBook {
    pub fn __constructor(env: Env, merchant: Address, asset: Address) {
        let instance = env.storage().instance();
        instance.set(&MERCHANT, &merchant);
        instance.set(&ASSET, &asset);
    }

    pub fn create(env: Env, id: u64, payer: Address, amount: i128, expiry: u64) {
        let persistent = env.storage().persistent();
        let merchant: Address = env.storage().instance().get(&MERCHANT).unwrap();
        merchant.require_auth();
        assert_with_error!(
            &env,
            !persistent.has(&DataKey::Invoices(id)),
            InvoiceError::Duplicate
        );
        assert_with_error!(
            &env,
            amount > 0 && payer != merchant,
            InvoiceError::InvalidTerms
        );
        assert_with_error!(
            &env,
            expiry > env.ledger().timestamp(),
            InvoiceError::Expired
        );
        persistent.set(
            &DataKey::Invoices(id),
            &Invoice {
                payer: payer.clone(),
                amount,
                expiry,
                status: Status::Open,
            },
        );
        Created {
            id,
            payer,
            amount,
            expiry,
        }
        .publish(&env);
    }

    fn load(env: &Env, id: u64) -> Invoice {
        let persistent = env.storage().persistent();
        assert_with_error!(
            env,
            persistent.has(&DataKey::Invoices(id)),
            InvoiceError::Missing
        );
        persistent.get(&DataKey::Invoices(id)).unwrap()
    }

    pub fn get(env: Env, id: u64) -> Invoice {
        let item = Self::load(&env, id);
        let state = if item.status == Status::Open && env.ledger().timestamp() >= item.expiry {
            Status::Expired
        } else {
            item.status
        };
        Invoice {
            status: state,
            ..item
        }
    }

    pub fn pay(env: Env, id: u64) {
        let instance = env.storage().instance();
        let item = Self::load(&env, id);
        item.payer.require_auth();
        assert_with_error!(&env, item.status == Status::Open, InvoiceError::Closed);
        assert_with_error!(
            &env,
            env.ledger().timestamp() < item.expiry,
            InvoiceError::Expired
        );
        env.storage().persistent().set(
            &DataKey::Invoices(id),
            &Invoice {
                status: Status::Paid,
                ..item.clone()
            },
        );
        token::TokenClient::new(&env, &instance.get(&ASSET).unwrap()).transfer(
            &item.payer,
            instance.get::<_, Address>(&MERCHANT).unwrap(),
            &item.amount,
        );
        Paid {
            id,
            payer: item.payer,
            amount: item.amount,
        }
        .publish(&env);
    }

    pub fn cancel(env: Env, id: u64) {
        env.storage()
            .instance()
            .get::<_, Address>(&MERCHANT)
            .unwrap()
            .require_auth();
        let item = Self::load(&env, id);
        assert_with_error!(&env, item.status == Status::Open, InvoiceError::Closed);
        assert_with_error!(
            &env,
            env.ledger().timestamp() < item.expiry,
            InvoiceError::Expired
        );
        env.storage().persistent().set(
            &DataKey::Invoices(id),
            &Invoice {
                status: Status::Cancelled,
                ..item.clone()
            },
        );
        Cancelled { id }.publish(&env);
    }
}
