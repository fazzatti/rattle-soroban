#![no_std]
use soroban_sdk::{
    contract, contractimpl,
    crypto::{bls12_381::Bls12381G1Affine, bn254::Bn254G1Affine},
    Bytes, BytesN, Env, Val,
};

#[contract]
pub struct Signatures;

#[contractimpl]
impl Signatures {
    pub fn hashes(e: Env, msg: Bytes) -> (BytesN<32>, BytesN<32>, Val, Val, Bytes) {
        let crypto = e.crypto();
        let hash = crypto.sha256(&msg);
        let other = crypto.keccak256(&msg);
        (
            hash.to_bytes(),
            other.to_bytes(),
            *hash.as_val(),
            hash.to_val(),
            Bytes::from_slice(crypto.env(), &hash.to_array()),
        )
    }

    pub fn ed(e: Env, key: BytesN<32>, msg: Bytes, sig: BytesN<64>) {
        e.crypto().ed25519_verify(&key, &msg, &sig);
    }

    pub fn p256(e: Env, key: BytesN<65>, msg: Bytes, sig: BytesN<64>) {
        let digest = e.crypto().sha256(&msg);
        e.crypto().secp256r1_verify(&key, &digest, &sig);
    }

    pub fn k256(e: Env, msg: Bytes, sig: BytesN<64>, id: u32) -> BytesN<65> {
        let hash = e.crypto().keccak256(&msg);
        e.crypto().secp256k1_recover(&hash, &sig, id)
    }

    pub fn verify44(e: Env, key: BytesN<1312>, msg: Bytes, sig: BytesN<2420>, ctx: Bytes) {
        e.crypto().ml_dsa_44_verify(&key, &msg, &sig, &ctx);
    }

    pub fn verify65(e: Env, key: BytesN<1952>, msg: Bytes, sig: BytesN<3309>, ctx: Bytes) {
        e.crypto().ml_dsa_65_verify(&key, &msg, &sig, &ctx);
    }

    pub fn verify87(e: Env, key: BytesN<2592>, msg: Bytes, sig: BytesN<4627>, ctx: Bytes) {
        e.crypto().ml_dsa_87_verify(&key, &msg, &sig, &ctx);
    }

    pub fn points(e: Env, a: BytesN<96>, b: BytesN<64>) -> (bool, bool) {
        let bls = e.crypto().bls12_381();
        let bn = e.crypto().bn254();
        (
            bls.g1_is_on_curve(&Bls12381G1Affine::from_bytes(a)),
            bn.g1_is_on_curve(&Bn254G1Affine::from_bytes(b)),
        )
    }
}
