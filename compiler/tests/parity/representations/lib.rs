#![no_std]
use soroban_sdk::{
    contract, contractimpl,
    crypto::{
        bls12_381::{Bls12381Fp, Bls12381Fp2, Bls12381G1Affine, Bls12381G2Affine},
        bn254::{Bn254Fp, Bn254G1Affine, Bn254G2Affine},
    },
    BytesN, Val,
};

#[contract]
pub struct Encodings;

#[contractimpl]
impl Encodings {
    pub fn echo(p: Bls12381G1Affine) -> Bls12381G1Affine {
        p
    }

    pub fn bls_first(raw: BytesN<96>) -> (BytesN<96>, BytesN<96>, Val, Val, BytesN<96>) {
        let point = Bls12381G1Affine::from_bytes(raw);
        let copy = Bls12381G1Affine::from_array(point.env(), &point.to_array());
        (
            point.to_bytes(),
            copy.as_bytes().clone(),
            *point.as_val(),
            copy.to_val(),
            copy.into_bytes(),
        )
    }

    pub fn bls_second(raw: BytesN<192>) -> (BytesN<192>, BytesN<192>, Val, Val, BytesN<192>) {
        let point = Bls12381G2Affine::from_bytes(raw);
        let copy = Bls12381G2Affine::from_array(point.env(), &point.to_array());
        (
            point.to_bytes(),
            copy.as_bytes().clone(),
            *point.as_val(),
            copy.to_val(),
            copy.into_bytes(),
        )
    }

    pub fn bls_field(raw: BytesN<48>) -> (BytesN<48>, BytesN<48>, Val, Val, BytesN<48>) {
        let point = Bls12381Fp::from_bytes(raw);
        let copy = Bls12381Fp::from_array(point.env(), &point.to_array());
        (
            point.to_bytes(),
            copy.as_bytes().clone(),
            *point.as_val(),
            copy.to_val(),
            copy.into_bytes(),
        )
    }

    pub fn bls_quadratic(raw: BytesN<96>) -> (BytesN<96>, BytesN<96>, Val, Val, BytesN<96>) {
        let point = Bls12381Fp2::from_bytes(raw);
        let copy = Bls12381Fp2::from_array(point.env(), &point.to_array());
        (
            point.to_bytes(),
            copy.as_bytes().clone(),
            *point.as_val(),
            copy.to_val(),
            copy.into_bytes(),
        )
    }

    pub fn bn_first(raw: BytesN<64>) -> (BytesN<64>, BytesN<64>, Val, Val, BytesN<64>) {
        let point = Bn254G1Affine::from_bytes(raw);
        let copy = Bn254G1Affine::from_array(point.env(), &point.to_array());
        (
            point.to_bytes(),
            copy.as_bytes().clone(),
            *point.as_val(),
            copy.to_val(),
            copy.into_bytes(),
        )
    }

    pub fn bn_second(raw: BytesN<128>) -> (BytesN<128>, BytesN<128>, Val, Val, BytesN<128>) {
        let point = Bn254G2Affine::from_bytes(raw);
        let copy = Bn254G2Affine::from_array(point.env(), &point.to_array());
        (
            point.to_bytes(),
            copy.as_bytes().clone(),
            *point.as_val(),
            copy.to_val(),
            copy.into_bytes(),
        )
    }

    pub fn bn_field(raw: BytesN<32>) -> (BytesN<32>, BytesN<32>, Val, Val, BytesN<32>) {
        let point = Bn254Fp::from_bytes(raw);
        let copy = Bn254Fp::from_array(point.env(), &point.to_array());
        (
            point.to_bytes(),
            copy.as_bytes().clone(),
            *point.as_val(),
            copy.to_val(),
            copy.into_bytes(),
        )
    }
}
