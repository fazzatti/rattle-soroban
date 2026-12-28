//! Interoperability with the published Stellar example vectors. The two
//! contracts take points as fixed-width, big-endian byte strings. Only
//! serialize the test data here. Both SDK guests use the Soroban host.
use super::{artifacts, Pair};
use num_bigint::BigUint;
use serde_json::Value;
use soroban_sdk::{contracttype, Bytes, Env, Vec, U256};
use std::fs;

#[contracttype]
struct Key {
    alpha: Bytes,
    beta: Bytes,
    delta: Bytes,
    gamma: Bytes,
    ic: Vec<Bytes>,
}
#[contracttype]
struct Proof {
    a: Bytes,
    b: Bytes,
    c: Bytes,
}

fn encoded(e: &Env, width: usize, parts: &[&Value]) -> Bytes {
    let mut out = std::vec![0;width*parts.len()];
    for (part, word) in parts.iter().zip(out.chunks_exact_mut(width)) {
        let value = part
            .as_str()
            .unwrap()
            .parse::<BigUint>()
            .unwrap()
            .to_bytes_be();
        word[width - value.len()..].copy_from_slice(&value);
    }
    Bytes::from_slice(e, &out)
}

fn verify(name: &'static str, width: usize, fixture: &str) {
    let p = Pair::new(name);
    let e = p.env();
    let dir = artifacts().join("fixtures").join(name).join(fixture);
    let load = |file: &str| -> Value {
        serde_json::from_slice(&fs::read(dir.join(file)).unwrap()).unwrap()
    };
    let proof = load("proof.json");
    let key = load("verification_key.json");
    let group1 = |v: &Value| encoded(e, width, &[&v[0], &v[1]]);
    let group2 = |v: &Value| encoded(e, width, &[&v[0][1], &v[0][0], &v[1][1], &v[1][0]]);
    let mut ic = Vec::new(e);
    for point in key["IC"].as_array().unwrap() {
        ic.push_back(group1(point));
    }
    let supplied = Key {
        alpha: group1(&key["vk_alpha_1"]),
        beta: group2(&key["vk_beta_2"]),
        gamma: group2(&key["vk_gamma_2"]),
        delta: group2(&key["vk_delta_2"]),
        ic,
    };
    let values = Proof {
        a: group1(&proof["pi_a"]),
        b: group2(&proof["pi_b"]),
        c: group1(&proof["pi_c"]),
    };
    let public = proof
        .get("publicSignals")
        .cloned()
        .unwrap_or_else(|| load("public.json"));
    let mut signals = Vec::new(e);
    for word in public.as_array().unwrap() {
        signals.push_back(U256::from_be_bytes(e, &encoded(e, 32, &[word])));
    }
    p.returns("verify_proof", (&supplied, &values, &signals), true);
    signals.set(0, U256::from_u32(e, 23));
    p.returns("verify_proof", (&supplied, &values, &signals), false);
    p.rejects("verify_proof", (&supplied, &values, Vec::<U256>::new(e)));
}

#[test]
fn bls_examples_match_published_inputs() {
    for style in ["gnark", "circom", "arkworks"] {
        verify("groth16_verifier_contracts_bls12_381_verifier", 48, style);
    }
}

#[test]
fn bn_example_matches_published_inputs() {
    verify("groth16_verifier_contracts_bn254_verifier", 32, "gnark");
}
