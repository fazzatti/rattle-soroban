//! ABI compatibility checks against the SDK using public, fixed test values.
use crate::Guest;
use soroban_sdk::{
    crypto::bls12_381::{Bls12381G1Affine as G1, Bls12381G2Affine as G2},
    vec, Bytes, BytesN, U256,
};

#[test]
fn bls_base_field_encodings_map_to_curve_points() {
    let g = Guest::new();
    let e = &g.env;
    let p = g.call::<BytesN<96>>("bls12_381_map_fp_to_g1", (BytesN::from_array(e, &[0; 48]),));
    assert!(g.call::<bool>("bls12_381_g1_is_on_curve", (p,)));
    let q = g.call::<BytesN<192>>(
        "bls12_381_map_fp2_to_g2",
        (BytesN::from_array(e, &[0; 96]),),
    );
    assert!(g.call::<bool>("bls12_381_g2_is_on_curve", (q,)));
}

#[test]
fn bls_g1_add_mul_and_msm_agree_with_the_sdk() {
    let g = Guest::new();
    let e = &g.env;
    let msg = Bytes::from_slice(e, b"receipt");
    let dst = Bytes::from_slice(e, b"SOROBAN_ABI_G1");
    let p = g.call::<G1>("bls12_381_hash_to_g1", (&msg, &dst));
    let sdk = e.crypto().bls12_381();
    assert_eq!(p.to_array(), sdk.hash_to_g1(&msg, &dst).to_array());
    assert!(g.call::<bool>("bls12_381_check_g1_is_in_subgroup", (&p,)));
    let twice = sdk.g1_add(&p, &p).to_array();
    assert_eq!(g.call::<G1>("bls12_381_g1_add", (&p, &p)).to_array(), twice);
    let n = U256::from_u32(e, 2);
    assert_eq!(g.call::<G1>("bls12_381_g1_mul", (&p, &n)).to_array(), twice);
    assert_eq!(
        g.call::<G1>("bls12_381_g1_msm", (vec![e, p], vec![e, n]))
            .to_array(),
        twice
    );
}

#[test]
fn bls_g2_uses_the_full_192_byte_point() {
    let g = Guest::new();
    let e = &g.env;
    let msg = Bytes::from_slice(e, b"settlement");
    let dst = Bytes::from_slice(e, b"SOROBAN_ABI_G2");
    let q = g.call::<G2>("bls12_381_hash_to_g2", (&msg, &dst));
    let sdk = e.crypto().bls12_381();
    assert_eq!(q.to_array(), sdk.hash_to_g2(&msg, &dst).to_array());
    assert!(g.call::<bool>("bls12_381_check_g2_is_in_subgroup", (&q,)));
    let twice = sdk.g2_add(&q, &q).to_array();
    assert_eq!(g.call::<G2>("bls12_381_g2_add", (&q, &q)).to_array(), twice);
    let n = U256::from_u32(e, 2);
    assert_eq!(g.call::<G2>("bls12_381_g2_mul", (&q, &n)).to_array(), twice);
    assert_eq!(
        g.call::<G2>("bls12_381_g2_msm", (vec![e, q], vec![e, n]))
            .to_array(),
        twice
    );
}

#[test]
fn the_bls_pairing_host_reads_both_vectors() {
    let g = Guest::new();
    let e = &g.env;
    let sdk = e.crypto().bls12_381();
    let msg = Bytes::from_slice(e, b"receipt");
    let p = sdk.hash_to_g1(&msg, &Bytes::from_slice(e, b"SOROBAN_ABI_G1"));
    let q = sdk.hash_to_g2(&msg, &Bytes::from_slice(e, b"SOROBAN_ABI_G2"));
    let inputs = vec![e, p.clone(), -&p];
    let pairs = vec![e, q.clone(), q];
    assert!(g.call::<bool>("bls12_381_multi_pairing_check", (inputs, pairs)));
}

#[test]
fn bls_scalar_calls_preserve_their_argument_widths() {
    let g = Guest::new();
    let n = |v| U256::from_u32(&g.env, v);
    assert_eq!(g.call::<U256>("bls12_381_fr_add", (n(4), n(2))), n(6));
    assert_eq!(g.call::<U256>("bls12_381_fr_sub", (n(4), n(2))), n(2));
    assert_eq!(g.call::<U256>("bls12_381_fr_mul", (n(4), n(2))), n(8));
    assert_eq!(g.call::<U256>("bls12_381_fr_pow", (n(4), 3u64)), n(64));
    let inv = g.call::<U256>("bls12_381_fr_inv", (n(9),));
    assert_eq!(g.call::<U256>("bls12_381_fr_mul", (n(9), inv)), n(1));
}

#[test]
fn bn254_uses_ethereum_point_encodings() {
    let g = Guest::new();
    let e = &g.env;
    let mut raw = [0; 64];
    raw[31] = 1;
    raw[63] = 2;
    let generator = BytesN::from_array(e, &raw);
    assert!(g.call::<bool>("bn254_g1_is_on_curve", (&generator,)));
    let n = U256::from_u32(e, 2);
    let two = g.call::<BytesN<64>>("bn254_g1_add", (&generator, &generator));
    assert_ne!(two, generator);
    assert_eq!(g.call::<BytesN<64>>("bn254_g1_mul", (&generator, &n)), two);
    assert_eq!(
        g.call::<BytesN<64>>("bn254_g1_msm", (vec![e, generator.clone()], vec![e, n])),
        two
    );
    let infinity = BytesN::from_array(e, &[0; 128]);
    assert!(g.call::<bool>(
        "bn254_multi_pairing_check",
        (vec![e, generator], vec![e, infinity])
    ));
}

#[test]
fn bn254_scalar_calls_preserve_their_argument_widths() {
    let g = Guest::new();
    let n = |v| U256::from_u32(&g.env, v);
    assert_eq!(g.call::<U256>("bn254_fr_add", (n(4), n(2))), n(6));
    assert_eq!(g.call::<U256>("bn254_fr_sub", (n(4), n(2))), n(2));
    assert_eq!(g.call::<U256>("bn254_fr_mul", (n(4), n(2))), n(8));
    assert_eq!(g.call::<U256>("bn254_fr_pow", (n(4), 3u64)), n(64));
    let inv = g.call::<U256>("bn254_fr_inv", (n(17),));
    assert_eq!(g.call::<U256>("bn254_fr_mul", (n(17), inv)), n(1));
}
