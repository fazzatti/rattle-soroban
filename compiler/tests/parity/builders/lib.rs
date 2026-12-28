#![no_std]
use soroban_sdk::{
    contract, contractargs, contractclient, contractimpl, contracttrait,
    crypto::bls12_381::{
        FP2_SERIALIZED_SIZE, FP_SERIALIZED_SIZE, G1_SERIALIZED_SIZE, G2_SERIALIZED_SIZE,
    },
    crypto::bn254::{
        BN254_FP_SERIALIZED_SIZE as F, BN254_G1_SERIALIZED_SIZE, BN254_G2_SERIALIZED_SIZE,
    },
    BytesN, Env, IntoVal, Val, Vec,
};

#[contractargs(name = "OrderArgs")]
#[contractclient(name = "OrderClient")]
pub trait Orders {
    fn reserve(e: Env, n: u32, expedited: bool);
    fn cancel_all();
}

#[contracttrait]
pub trait Route {
    fn estimate(e: Env, station: u32) -> u32;
}

#[contract]
pub struct Builders;

#[contractimpl]
impl Builders {
    pub fn pack(e: Env, n: u32, fast: bool) -> (Vec<Val>, Vec<Val>, Vec<Val>, Vec<Val>) {
        let r = OrderArgs::reserve(&n, &fast);

        OrderArgs::cancel_all();
        let size = RouteArgs::estimate(&n);
        let own = BuildersArgs::pack(&n, &fast);
        (
            r.into_val(&e),
            ().into_val(&e),
            size.into_val(&e),
            own.into_val(&e),
        )
    }

    pub fn widths() -> (u32, u32, u32, u32, u32, u32, u32) {
        (
            FP_SERIALIZED_SIZE as u32,
            FP2_SERIALIZED_SIZE as u32,
            G1_SERIALIZED_SIZE as u32,
            G2_SERIALIZED_SIZE as u32,
            F as u32,
            BN254_G1_SERIALIZED_SIZE as u32,
            BN254_G2_SERIALIZED_SIZE as u32,
        )
    }

    pub fn blank(e: Env) -> BytesN<32> {
        let a: BytesN<F> = BytesN::from_array(&e, &[0; F]);
        a
    }
}
