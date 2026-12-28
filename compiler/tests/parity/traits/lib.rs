#![no_std]
#![crate_name = "reference_traits"]

use soroban_sdk::{
    contract, contractargs, contractclient, contractimpl, contractspecfn, contracttrait, Address,
    Bytes, Env, IntoVal, Val, Vec,
};

#[contract]
pub struct Policy;

pub type Units = u32;

#[contracttrait]
pub trait Schedule {
    fn quota(env: &Env) -> Units;

    /// Available units after earlier orders.
    fn available(env: &Env, used: u32) -> u32 {
        Self::quota(env).saturating_sub(used)
    }

    fn reset_after() -> u32 {
        10
    }
}

#[contractimpl(contracttrait)]
impl Schedule for Policy {
    fn quota(_e: &Env) -> u32 {
        Self::QUOTA
    }

    /// The merchant overrides the default.
    fn reset_after() -> u32 {
        20
    }
}

pub trait Limits {
    type Order;

    fn capacity(n: u32) -> u32 {
        n.min(100)
    }

    fn reserve(n: Self::Order) -> Self::Order;
}

pub struct OrderSpec;

#[contractspecfn(name = "OrderSpec", export = false)]
#[contractclient(name = "OrderClient")]
#[contractargs(name = "OrderArgs")]
#[contractimpl]
impl Limits for Policy {
    type Order = u32;

    fn reserve(amount: Self::Order) -> Self::Order {
        Self::capacity(amount)
    }
}

pub mod limits {
    use soroban_sdk::{contracttrait, Env};

    #[contracttrait(
        client_name = "Ledger",
        args_name = "Inputs",
        spec_name = "Schema",
        spec_export = false,
        crate_path = "soroban_sdk"
    )]
    pub trait DailyLimit {
        /// Current policy limit.
        fn reserve(env: Env, requested: u32) -> u32;
    }
}

pub struct SetupSpec;

#[contractspecfn(name = "SetupSpec", export = false)]
#[contractargs(name = "SetupArgs")]
#[contractclient(name = "SetupClient")]
pub trait Deployment {
    /// Set the initial quota.
    fn __constructor(e: Env, limit: u32);
    fn quota(e: Env) -> u32;
}

#[contractimpl]
impl Policy {
    const QUOTA: Units = 32;

    pub fn available_schema(e: Env) -> Bytes {
        Bytes::from_slice(&e, &ScheduleSpec::spec_xdr_available())
    }

    pub fn reserve_schema(e: Env) -> Bytes {
        Bytes::from_slice(&e, &limits::Schema::spec_xdr_reserve())
    }

    pub fn setup_schema(e: Env) -> Bytes {
        Bytes::from_slice(&e, &SetupSpec::spec_xdr___constructor())
    }

    pub fn setup(e: Env, n: u32) -> (Vec<Val>, Vec<Val>) {
        let create = SetupArgs::__constructor(&n);
        let reserve = limits::Inputs::reserve(&n);
        (create.into_val(&e), reserve.into_val(&e))
    }

    pub fn order(e: Env, to: Address, n: u32) -> (u32, Vec<Val>, Bytes) {
        let units = OrderClient::new(&e, &to).reserve(&n);
        let args = OrderArgs::reserve(&n);
        let schema = Bytes::from_slice(&e, &OrderSpec::spec_xdr_reserve());
        (units, args.into_val(&e), schema)
    }
}
