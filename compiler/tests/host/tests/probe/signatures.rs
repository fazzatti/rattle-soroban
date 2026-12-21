//! Exercise host primitives with signatures produced by standard libraries.
//! These deterministic inputs only exist inside the local test environment.
use crate::Guest;
use ed25519_dalek::Signer;
use ml_dsa::{MlDsa44, MlDsa65, MlDsa87};
use soroban_sdk::{Bytes, BytesN};

#[test]
fn digests_match_the_sdk() {
    let g = Guest::new();
    let msg = Bytes::from_slice(&g.env, b"verify receipt");
    assert_eq!(
        g.call::<BytesN<32>>("compute_hash_sha256", (&msg,)),
        g.env.crypto().sha256(&msg).to_bytes()
    );
    assert_eq!(
        g.call::<BytesN<32>>("compute_hash_keccak256", (&msg,)),
        g.env.crypto().keccak256(&msg).to_bytes()
    );
}

#[test]
fn the_host_verifies_the_original_ed25519_message() {
    let g = Guest::new();
    let owner = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
    let msg = b"authorize grant";
    let key = Bytes::from_slice(&g.env, owner.verifying_key().as_bytes());
    let signature = Bytes::from_slice(&g.env, &owner.sign(msg).to_bytes());
    g.call::<()>(
        "verify_sig_ed25519",
        (key, Bytes::from_slice(&g.env, msg), signature),
    );
}

#[test]
fn the_host_verifies_an_es256_prehash() {
    use p256::ecdsa::{signature::hazmat::PrehashSigner, Signature, SigningKey};
    let g = Guest::new();
    let owner = SigningKey::from_slice(&[8; 32]).unwrap();
    let key = Bytes::from_slice(
        &g.env,
        owner.verifying_key().to_encoded_point(false).as_bytes(),
    );
    let digest = [0x6b; 32];
    let sig: Signature = owner.sign_prehash(&digest).unwrap();
    let sig = Bytes::from_slice(&g.env, &sig.normalize_s().unwrap_or(sig).to_bytes());
    g.call::<()>(
        "verify_sig_ecdsa_secp256r1",
        (key, Bytes::from_slice(&g.env, &digest), sig),
    );
}

#[test]
fn the_secp256k1_signature_identifies_the_expected_public_key() {
    let g = Guest::new();
    let owner = k256::ecdsa::SigningKey::from_slice(&[5; 32]).unwrap();
    let digest = [0x6c; 32];
    let (sig, rec) = owner.sign_prehash_recoverable(&digest).unwrap();
    let sig = Bytes::from_slice(&g.env, &sig.to_bytes());
    let key = g.call::<Bytes>(
        "recover_key_ecdsa_secp256k1",
        (
            Bytes::from_slice(&g.env, &digest),
            sig,
            u32::from(rec.to_byte()),
        ),
    );
    assert_eq!(
        key,
        Bytes::from_slice(
            &g.env,
            owner.verifying_key().to_encoded_point(false).as_bytes()
        )
    );
}

#[path = "../../signing.rs"]
mod signing;
use signing::signed;

#[test]
fn the_host_verifies_ml_dsa_44_with_context() {
    let g = Guest::new();
    g.call::<()>("verify_sig_ml_dsa_44", signed::<MlDsa44>(&g.env));
}

#[test]
fn the_host_verifies_ml_dsa_65_with_context() {
    let g = Guest::new();
    g.call::<()>("verify_sig_ml_dsa_65", signed::<MlDsa65>(&g.env));
}

#[test]
fn the_host_verifies_ml_dsa_87_with_context() {
    let g = Guest::new();
    g.call::<()>("verify_sig_ml_dsa_87", signed::<MlDsa87>(&g.env));
}
