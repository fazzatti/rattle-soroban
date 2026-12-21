//! Compare SDK host operations on public test data and local signatures.
use super::Pair;
use ed25519_dalek::Signer;
use ml_dsa::{MlDsa44, MlDsa65, MlDsa87};
use soroban_sdk::{Bytes, BytesN};

#[path = "../../host/signing.rs"]
mod signing;

#[test]
fn returned_digests_match_sdk_bytes_and_values() {
    let p = Pair::new("signatures");
    for data in [b"".as_slice(), b"ledger entry", &[0xff; 129]] {
        let m = Bytes::from_slice(p.env(), data);
        let a = p.env().crypto().sha256(&m).to_bytes();
        let b = p.env().crypto().keccak256(&m).to_bytes();
        p.returns("hashes", (&m,), (a.clone(), b, a.clone(), a.clone(), a));
    }
}

#[test]
fn valid_ed25519_signature_accepts_the_original_message() {
    let p = Pair::new("signatures");
    let owner = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
    let key = BytesN::from_array(p.env(), owner.verifying_key().as_bytes());
    let msg = b"authorize grant";
    let sig = BytesN::from_array(p.env(), &owner.sign(msg).to_bytes());
    p.returns("ed", (key, Bytes::from_slice(p.env(), msg), sig), ());
}

#[test]
fn ed25519_rejects_a_different_message() {
    let p = Pair::new("signatures");
    let owner = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
    let key = BytesN::from_array(p.env(), owner.verifying_key().as_bytes());
    let sig = BytesN::from_array(p.env(), &owner.sign(b"one").to_bytes());
    p.rejects("ed", (key, Bytes::from_slice(p.env(), b"two"), sig));
}

#[test]
fn p256_verifies_the_sha256_digest_of_the_input() {
    use p256::ecdsa::{signature::hazmat::PrehashSigner, Signature, SigningKey};
    let p = Pair::new("signatures");
    let e = p.env();
    let owner = SigningKey::from_slice(&[8; 32]).unwrap();
    let key = Bytes::from_slice(e, owner.verifying_key().to_encoded_point(false).as_bytes());
    let m = Bytes::from_slice(e, b"receipt");
    let sig: Signature = owner
        .sign_prehash(&e.crypto().sha256(&m).to_array())
        .unwrap();
    let sig = Bytes::from_slice(e, &sig.normalize_s().unwrap_or(sig).to_bytes());
    p.returns("p256", (key, m, sig), ());
}

#[test]
fn k256_returns_the_signers_public_key() {
    let p = Pair::new("signatures");
    let e = p.env();
    let owner = k256::ecdsa::SigningKey::from_slice(&[5; 32]).unwrap();
    let msg = Bytes::from_slice(e, b"receipt");
    let (sig, rec) = owner
        .sign_prehash_recoverable(&e.crypto().keccak256(&msg).to_array())
        .unwrap();
    let key = Bytes::from_slice(e, owner.verifying_key().to_encoded_point(false).as_bytes());
    p.returns(
        "k256",
        (
            msg,
            Bytes::from_slice(e, &sig.to_bytes()),
            u32::from(rec.to_byte()),
        ),
        key,
    );
}

#[test]
fn verifies_ml_dsa_44_with_context() {
    let p = Pair::new("signatures");
    p.returns("verify44", signing::signed::<MlDsa44>(p.env()), ());
}

#[test]
fn verifies_ml_dsa_65_with_context() {
    let p = Pair::new("signatures");
    p.returns("verify65", signing::signed::<MlDsa65>(p.env()), ());
}

#[test]
fn verifies_ml_dsa_87_with_context() {
    let p = Pair::new("signatures");
    p.returns("verify87", signing::signed::<MlDsa87>(p.env()), ());
}

#[test]
fn ml_dsa_verification_binds_the_context() {
    let p = Pair::new("signatures");
    let (key, msg, sig, _) = signing::signed::<MlDsa44>(p.env());
    p.rejects(
        "verify44",
        (key, msg, sig, Bytes::from_slice(p.env(), b"other")),
    );
}

#[test]
fn checks_public_curve_encodings_via_the_same_host_apis() {
    use soroban_sdk::crypto::bls12_381::Bls12381Fp;
    let p = Pair::new("signatures");
    let e = p.env();
    let bls = e
        .crypto()
        .bls12_381()
        .map_fp_to_g1(&Bls12381Fp::from_bytes(BytesN::from_array(e, &[0; 48])));
    let mut bn = [0; 64];
    bn[31] = 1;
    bn[63] = 2;
    p.returns(
        "points",
        (bls.to_bytes(), BytesN::from_array(e, &bn)),
        (true, true),
    );
}
