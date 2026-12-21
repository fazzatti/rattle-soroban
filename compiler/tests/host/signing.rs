//! Deterministic library-generated test data for both host suites.
use ml_dsa::{MlDsaParams, SigningKey};
use soroban_sdk::{Bytes, Env};

pub fn signed<P: MlDsaParams>(e: &Env) -> (Bytes, Bytes, Bytes, Bytes) {
    let secret = SigningKey::<P>::from_seed(&[7; 32].into());
    let message = b"ledger entry";
    let domain = b"rattle-host-test";
    let signature = secret
        .expanded_key()
        .sign_deterministic(message, domain)
        .unwrap()
        .encode();
    let public = secret.expanded_key().verifying_key().encode();
    (
        Bytes::from_slice(e, &public),
        Bytes::from_slice(e, message),
        Bytes::from_slice(e, &signature),
        Bytes::from_slice(e, domain),
    )
}
