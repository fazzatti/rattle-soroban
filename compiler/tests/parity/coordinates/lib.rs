#![no_std]
use soroban_sdk::{
    contract, contractimpl,
    crypto::{
        bls12_381::{Bls12381Fp, Bls12381Fp2, Bls12381Fr, Bls12381G1Affine, Bls12381G2Affine},
        bn254::{Bn254Fp, Bn254Fr, Bn254G1Affine},
    },
    Env, TryFromVal, Val, Vec, U256,
};

#[contract]
pub struct Coordinates;

#[contractimpl]
impl Coordinates {
    pub fn fields(a: Bn254Fp, b: Bls12381Fp, c: Bls12381Fp2) -> (Bn254Fp, Bls12381Fp, Bls12381Fp2) {
        (-a, -b, -c)
    }

    pub fn unpack(e: Env, x: Val) -> Option<Bls12381Fp> {
        Bls12381Fp::try_from_val(&e, &x).ok()
    }

    pub fn decode(d: (Bls12381Fr, Bn254Fr)) -> (Bls12381Fr, Bn254Fr) {
        d
    }

    pub fn first(xs: Vec<Bn254Fr>) -> Option<U256> {
        xs.first().map(|x| x.to_u256())
    }

    pub fn add(a: Bn254Fr, b: Bn254Fr) -> (Bn254Fr, Bn254Fr, Bn254Fr) {
        (a.clone() + b.clone(), a.clone() - b.clone(), a * b)
    }

    pub fn combine(a: Bls12381Fr, b: Bls12381Fr) -> (Bls12381Fr, Bls12381Fr, Bls12381Fr) {
        (a.clone() + b.clone(), a.clone() - b.clone(), a * b)
    }

    pub fn point(p: Bn254G1Affine, n: Bn254Fr) -> Bn254G1Affine {
        p.clone() + p * n
    }

    pub fn both(
        x: Bls12381G1Affine,
        y: Bls12381G2Affine,
        n: Bls12381Fr,
    ) -> (Bls12381G1Affine, Bls12381G2Affine) {
        (x.clone() + x * n.clone(), y.clone() + y * n)
    }

    pub fn reverse(
        x: Bls12381G1Affine,
        y: Bls12381G2Affine,
        z: Bn254G1Affine,
    ) -> (Bls12381G1Affine, Bls12381G2Affine, Bn254G1Affine) {
        (-x, -y, -z)
    }
}
