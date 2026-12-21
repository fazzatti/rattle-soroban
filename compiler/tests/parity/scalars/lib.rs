#![no_std]
use soroban_sdk::{
    contract, contractimpl,
    crypto::{bls12_381::Bls12381Fr, bn254::Bn254Fr},
    BytesN, Env, Val, U256,
};

#[contract]
pub struct Scalars;

#[contractimpl]
impl Scalars {
    pub fn bls_encoding(v: U256, bytes: BytesN<32>) -> (U256, U256, BytesN<32>, Val, Val, u32) {
        let n = Bls12381Fr::from_u256(v);
        let m = Bls12381Fr::from_bytes(bytes);
        (
            n.to_u256(),
            m.as_u256().clone(),
            m.to_bytes(),
            *n.as_val(),
            n.to_val(),
            n.env().ledger().sequence(),
        )
    }

    pub fn bn_encoding(v: U256, bytes: BytesN<32>) -> (U256, U256, BytesN<32>, Val, Val, u32) {
        let n = Bn254Fr::from_u256(v);
        let m = Bn254Fr::from_bytes(bytes);
        (
            n.to_u256(),
            m.as_u256().clone(),
            m.to_bytes(),
            *n.as_val(),
            n.to_val(),
            n.env().ledger().sequence(),
        )
    }

    pub fn bls_ops(
        e: Env,
        a: U256,
        b: U256,
        n: u64,
    ) -> (U256, U256, U256, U256, U256, U256, U256, u32) {
        let x = Bls12381Fr::from_u256(a);
        let y = Bls12381Fr::from_u256(b);
        let c = e.crypto().bls12_381();
        (
            c.fr_add(&x, &y).to_u256(),
            c.fr_sub(&x, &y).to_u256(),
            c.fr_mul(&x, &y).to_u256(),
            c.fr_pow(&x, n).to_u256(),
            x.pow(n).to_u256(),
            c.fr_inv(&y).to_u256(),
            y.inv().to_u256(),
            c.env().ledger().sequence(),
        )
    }

    pub fn bn_ops(
        e: Env,
        a: U256,
        b: U256,
        n: u64,
    ) -> (U256, U256, U256, U256, U256, U256, U256, u32) {
        let x = Bn254Fr::from_u256(a);
        let y = Bn254Fr::from_u256(b);
        let c = e.crypto().bn254();
        (
            c.fr_add(&x, &y).to_u256(),
            c.fr_sub(&x, &y).to_u256(),
            c.fr_mul(&x, &y).to_u256(),
            c.fr_pow(&x, n).to_u256(),
            x.pow(n).to_u256(),
            c.fr_inv(&y).to_u256(),
            y.inv().to_u256(),
            c.env().ledger().sequence(),
        )
    }
}
