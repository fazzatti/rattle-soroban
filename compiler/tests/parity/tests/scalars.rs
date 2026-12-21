use super::Pair;
use soroban_sdk::{
    crypto::{bls12_381::Bls12381Fr, bn254::Bn254Fr},
    BytesN, U256,
};

#[test]
fn a_bls_scalar_is_canonical_on_both_constructor_paths() {
    let p = Pair::new("scalars");
    let bytes = BytesN::from_array(p.env(), &[255u8; 32]);
    let value = U256::max_value(p.env());
    let n = Bls12381Fr::from_u256(value.clone());
    let expect = n.to_u256();
    assert_ne!(value, expect);
    p.returns(
        "bls_encoding",
        (value, bytes),
        (&expect, &expect, n.to_bytes(), &expect, &expect, 100u32),
    );
}

#[test]
fn a_bn_scalar_is_canonical_on_both_constructor_paths() {
    let p = Pair::new("scalars");
    let bytes = BytesN::from_array(p.env(), &[255u8; 32]);
    let value = U256::max_value(p.env());
    let n = Bn254Fr::from_u256(value.clone());
    let expect = n.to_u256();
    assert_ne!(value, expect);
    p.returns(
        "bn_encoding",
        (value, bytes),
        (&expect, &expect, n.to_bytes(), &expect, &expect, 100u32),
    );
}

#[test]
fn the_bls_service_and_the_value_methods_share_the_same_host_results() {
    let p = Pair::new("scalars");
    let n = |x| U256::from_u32(p.env(), x);
    p.returns(
        "bls_ops",
        (n(3), n(1), 3u64),
        (n(4), n(2), n(3), n(27), n(27), n(1), n(1), 100u32),
    );
}

#[test]
fn the_bn_service_and_the_value_methods_share_the_same_host_results() {
    let p = Pair::new("scalars");
    let n = |x| U256::from_u32(p.env(), x);
    p.returns(
        "bn_ops",
        (n(3), n(1), 3u64),
        (n(4), n(2), n(3), n(27), n(27), n(1), n(1), 100u32),
    );
}

#[test]
fn zero_is_rejected_by_the_bls_inverse() {
    let p = Pair::new("scalars");
    p.rejects(
        "bls_ops",
        (U256::from_u32(p.env(), 2), U256::from_u32(p.env(), 0), 0u64),
    );
}

#[test]
fn zero_is_rejected_by_the_bn_inverse() {
    let p = Pair::new("scalars");
    p.rejects(
        "bn_ops",
        (U256::from_u32(p.env(), 2), U256::from_u32(p.env(), 0), 0u64),
    );
}
