#![no_std]
use soroban_sdk::{
    contract, contractimpl,
    crypto::{
        bls12_381::{Bls12381Fp, Bls12381Fp2, Bls12381Fr, Bls12381G1Affine, Bls12381G2Affine},
        bn254::{Bn254Fr, Bn254G1Affine, Bn254G2Affine},
    },
    vec, Bytes, BytesN, Env, Vec, U256,
};

#[contract]
pub struct Groups;

#[contractimpl]
impl Groups {
    pub fn hash(e: Env, msg: Bytes, dst: Bytes) -> (Bls12381G1Affine, Bls12381G2Affine) {
        let c = e.crypto().bls12_381();
        (c.hash_to_g1(&msg, &dst), c.hash_to_g2(&msg, &dst))
    }

    pub fn mapped(
        e: Env,
        a: BytesN<48>,
        b: BytesN<96>,
    ) -> (BytesN<96>, BytesN<96>, BytesN<192>, BytesN<192>) {
        let c = e.crypto().bls12_381();
        let fp = Bls12381Fp::from_bytes(a);
        let fp2 = Bls12381Fp2::from_bytes(b);
        (
            fp.map_to_g1().to_bytes(),
            c.map_fp_to_g1(&fp).to_bytes(),
            fp2.map_to_g2().to_bytes(),
            c.map_fp2_to_g2(&fp2).to_bytes(),
        )
    }

    pub fn inspect(
        e: Env,
        p: Bls12381G1Affine,
        q: Bls12381G2Affine,
    ) -> (bool, bool, bool, bool, bool, bool) {
        let c = e.crypto().bls12_381();
        (
            c.g1_is_on_curve(&p),
            c.g2_is_on_curve(&q),
            c.g1_is_in_subgroup(&p),
            c.g2_is_in_subgroup(&q),
            p.is_in_subgroup(),
            q.is_in_subgroup(),
        )
    }

    pub fn checked_g1(
        e: Env,
        p: Bls12381G1Affine,
    ) -> (Option<Bls12381G1Affine>, Option<Bls12381G1Affine>) {
        (
            p.checked_add(&p),
            e.crypto().bls12_381().g1_checked_add(&p, &p),
        )
    }

    pub fn checked_g2(
        e: Env,
        q: Bls12381G2Affine,
    ) -> (Option<Bls12381G2Affine>, Option<Bls12381G2Affine>) {
        (
            q.checked_add(&q),
            e.crypto().bls12_381().g2_checked_add(&q, &q),
        )
    }

    pub fn first(e: Env, p: Bls12381G1Affine, n: U256) -> (BytesN<96>, BytesN<96>, BytesN<96>) {
        let c = e.crypto().bls12_381();
        let s = Bls12381Fr::from_u256(n);
        (
            c.g1_add(&p, &p).to_bytes(),
            c.g1_mul(&p, &s).to_bytes(),
            c.g1_msm(vec![&e, p], vec![&e, s]).to_bytes(),
        )
    }

    pub fn second(e: Env, q: Bls12381G2Affine, n: U256) -> (BytesN<192>, BytesN<192>, BytesN<192>) {
        let c = e.crypto().bls12_381();
        let s = Bls12381Fr::from_u256(n);
        (
            c.g2_add(&q, &q).to_bytes(),
            c.g2_mul(&q, &s).to_bytes(),
            c.g2_msm(vec![&e, q], vec![&e, s]).to_bytes(),
        )
    }

    pub fn check(e: Env, left: Vec<Bls12381G1Affine>, right: Vec<Bls12381G2Affine>) -> bool {
        e.crypto().bls12_381().pairing_check(left, right)
    }

    pub fn bn_add(e: Env, p: Bn254G1Affine, n: U256) -> (BytesN<64>, BytesN<64>, BytesN<64>) {
        let c = e.crypto().bn254();
        let s = Bn254Fr::from_u256(n);
        (
            c.g1_add(&p, &p).to_bytes(),
            c.g1_mul(&p, &s).to_bytes(),
            c.g1_msm(vec![&e, p], vec![&e, s]).to_bytes(),
        )
    }

    pub fn bn_check(e: Env, left: Vec<Bn254G1Affine>, right: Vec<Bn254G2Affine>) -> bool {
        e.crypto().bn254().pairing_check(left, right)
    }
}
