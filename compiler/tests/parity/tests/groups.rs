use super::Pair;
use soroban_sdk::{
    crypto::{
        bls12_381::{Bls12381Fp, Bls12381Fp2, Bls12381G1Affine, Bls12381G2Affine},
        bn254::Bn254G1Affine,
    },
    vec, Bytes, BytesN, Env, Vec, U256,
};

fn message(e: &Env) -> (Bytes, Bytes) {
    (
        Bytes::from_slice(e, b"receipt"),
        Bytes::from_slice(e, b"SOROBAN_SDK_TEST"),
    )
}

pub(super) fn points(e: &Env) -> (Bls12381G1Affine, Bls12381G2Affine) {
    let (msg, dst) = message(e);
    let c = e.crypto().bls12_381();
    (c.hash_to_g1(&msg, &dst), c.hash_to_g2(&msg, &dst))
}

pub(super) fn generator(e: &Env) -> Bn254G1Affine {
    let mut raw = [0u8; 64];
    raw[31] = 1;
    raw[63] = 2;
    Bn254G1Affine::from_bytes(BytesN::from_array(e, &raw))
}

#[test]
fn both_sdk_hash_operations_pass_through_the_domain_tag() {
    let p = Pair::new("groups");
    p.returns("hash", message(p.env()), points(p.env()));
}

#[test]
fn field_mapping_views_match_the_sdk_group_encodings() {
    let p = Pair::new("groups");
    let a = BytesN::from_array(p.env(), &[0u8; 48]);
    let b = BytesN::from_array(p.env(), &[0u8; 96]);
    let x = Bls12381Fp::from_bytes(a.clone()).map_to_g1().to_bytes();
    let y = Bls12381Fp2::from_bytes(b.clone()).map_to_g2().to_bytes();
    p.returns("mapped", (a, b), (&x, &x, &y, &y));
}

#[test]
fn typed_points_survive_the_public_abi() {
    let p = Pair::new("groups");
    p.returns(
        "inspect",
        points(p.env()),
        (true, true, true, true, true, true),
    );
}

#[test]
fn the_first_checked_sum_and_its_option_encoding_match() {
    let p = Pair::new("groups");
    let (x, _) = points(p.env());
    let sum = x.checked_add(&x);
    assert!(sum.is_some());
    p.returns("checked_g1", (&x,), (&sum, &sum));
}

#[test]
fn the_second_checked_sum_and_its_option_encoding_match() {
    let p = Pair::new("groups");
    let (_, x) = points(p.env());
    let sum = x.checked_add(&x);
    assert!(sum.is_some());
    p.returns("checked_g2", (&x,), (&sum, &sum));
}

#[test]
fn first_group_operations_preserve_the_fixed_width() {
    let p = Pair::new("groups");
    let (x, _) = points(p.env());
    let expected = p.env().crypto().bls12_381().g1_add(&x, &x).to_bytes();
    p.returns(
        "first",
        (&x, U256::from_u32(p.env(), 2)),
        (&expected, &expected, &expected),
    );
}

#[test]
fn second_group_operations_preserve_the_fixed_width() {
    let p = Pair::new("groups");
    let (_, x) = points(p.env());
    let expected = p.env().crypto().bls12_381().g2_add(&x, &x).to_bytes();
    p.returns(
        "second",
        (&x, U256::from_u32(p.env(), 2)),
        (&expected, &expected, &expected),
    );
}

#[test]
fn a_bls_pairing_receives_both_ordered_vectors() {
    let p = Pair::new("groups");
    let e = p.env();
    let (x, y) = points(e);
    p.returns(
        "check",
        (vec![e, x.clone(), -&x], vec![e, y.clone(), y]),
        true,
    );
}

#[test]
fn a_failed_pairing_is_a_boolean_result() {
    let p = Pair::new("groups");
    let e = p.env();
    let (x, y) = points(e);
    p.returns("check", (vec![e, x], vec![e, y]), false);
}

#[test]
fn mismatched_pairing_lengths_fail_in_the_host() {
    let p = Pair::new("groups");
    let e = p.env();
    let (x, _) = points(e);
    p.rejects("check", (vec![e, x], Vec::<Bls12381G2Affine>::new(e)));
}

#[test]
fn bn_operations_use_the_bn_encoding_and_service() {
    let p = Pair::new("groups");
    let e = p.env();
    let g = generator(e);
    let expected = e.crypto().bn254().g1_add(&g, &g).to_bytes();
    p.returns(
        "bn_add",
        (g, U256::from_u32(e, 2)),
        (&expected, &expected, &expected),
    );
}

#[test]
fn bn_pairing_accepts_the_sdk_identity_encoding() {
    let p = Pair::new("groups");
    let e = p.env();
    let infinity = BytesN::from_array(e, &[0u8; 128]);
    p.returns("bn_check", (vec![e, generator(e)], vec![e, infinity]), true);
}
