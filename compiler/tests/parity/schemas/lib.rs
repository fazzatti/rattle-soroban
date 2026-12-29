#![no_std]
#![crate_name = "reference_schemas"]

use soroban_sdk::{
    contract, contractclient, contracterror, contractevent, contractimpl, contractspecfn,
    contracttype, Address, Bytes, Env,
};

pub mod bidding {
    use soroban_sdk::contracttype;

    pub struct PriceSpec;

    /// Winning lot and price.
    #[contracttype]
    #[derive(Clone)]
    pub struct Award {
        pub lot: u32,
        /// Price in stroops.
        pub amount: u32,
    }
}
use bidding::Award;

#[contractspecfn(name = "bidding::PriceSpec", export = false)]
#[contractclient(name = "PriceClient")]
pub trait PriceFeed {
    fn low(amount: u64) -> u32 {
        amount.min(99) as u32
    }
}

#[contracttype]
#[derive(Clone)]
pub enum Status {
    Open,
    Paid(Award),
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Rejection {
    Closed = 9,
    LowBid = 3,
}

#[contractevent(topics=["auction","award"])]
pub struct Settled {
    #[topic]
    pub lot: u32,
    pub winner: Award,
}

type Unit = ();
const HOOK: [u8; 28] = Schemas::spec_xdr_implicit();

#[contract]
pub struct Schemas;

#[contractimpl]
impl Schemas {
    /// Quote one winning lot.
    pub fn quote(_lot: u32, price: u32) -> u32 {
        price
    }
    pub fn award(a: Award) -> Award {
        a
    }
    pub fn implicit() {}
    pub fn explicit() -> () {}
    pub fn alias() -> Unit {}

    pub fn quote_schema(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Self::spec_xdr_quote())
    }
    pub fn award_schema(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Schemas::spec_xdr_award())
    }
    pub fn lot_type(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Award::spec_xdr())
    }
    pub fn status_type(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Status::spec_xdr())
    }
    pub fn failure_type(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Rejection::spec_xdr())
    }
    pub fn event_type(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Settled::spec_xdr())
    }
    pub fn no_output(e: Env) -> Bytes {
        Bytes::from_slice(&e, &HOOK)
    }
    pub fn unit_output(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Schemas::spec_xdr_explicit())
    }
    pub fn alias_output(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Schemas::spec_xdr_alias())
    }
    pub fn price_schema(e: Env) -> Bytes {
        Bytes::from_slice(&e, &bidding::PriceSpec::spec_xdr_low())
    }
    pub fn remote_price(e: Env, target: Address, amount: u64) -> u32 {
        PriceClient::new(&e, &target).low(&amount)
    }
}
