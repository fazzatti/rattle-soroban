//! Optional SDK features. Exercise the same host with SDK-provided
//! parameter sets, normal test signatures and both address kinds.
use super::Pair;
use soroban_poseidon::{Field, Poseidon2Config, Poseidon2Sponge, PoseidonConfig, PoseidonSponge};
use soroban_sdk::crypto::bn254::Bn254Fr;
use soroban_sdk::{vec, xdr::ToXdr, Address, Bytes, BytesN, Vec, U256};

#[test]
fn address_roundtrips_preserve_the_kind_and_every_identifier_byte() {
    let p = Pair::new("sdkextras");
    let e = p.env();
    let zero = Address::from_str(
        e,
        "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
    );
    let mut cases = std::collections::BTreeSet::new();
    for (account, address) in [(true, zero), (false, p.rust.address.clone())] {
        let xdr = address.clone().to_xdr(e);
        let body = xdr.slice(if account { 12.. } else { 8.. });
        p.returns("parts", (&address,), Some((account, body.clone())));
        p.returns("identity", (&address,), Some(address.clone()));
        p.returns("assemble", (account, body), address);
        cases.insert(if account {
            "AccountIdPublicKeyEd25519"
        } else {
            "ContractIdHash"
        });
    }
    super::variants::require("AddressPayload", cases);
}

#[test]
fn raw_sdk_endpoints_receive_the_digest_unchanged() {
    use p256::ecdsa::{signature::hazmat::PrehashSigner, Signature, SigningKey};
    let p = Pair::new("sdkextras");
    let e = p.env();
    p.returns("service", (), e.ledger().sequence());
    let msg = Bytes::from_slice(e, b"receipt");
    let digest = e.crypto().sha256(&msg).to_bytes();
    let owner = SigningKey::from_slice(&[8; 32]).unwrap();
    let sig: Signature = owner.sign_prehash(&digest.to_array()).unwrap();
    let sig = Bytes::from_slice(e, &sig.normalize_s().unwrap_or(sig).to_bytes());
    let key = Bytes::from_slice(e, owner.verifying_key().to_encoded_point(false).as_bytes());
    p.returns("p256", (&key, &digest, &sig), ());
    p.rejects("p256", (&key, BytesN::from_array(e, &[0; 32]), &sig));
    let owner = k256::ecdsa::SigningKey::from_slice(&[5; 32]).unwrap();
    let (sig, id) = owner.sign_prehash_recoverable(&digest.to_array()).unwrap();
    let sig = Bytes::from_slice(e, &sig.to_bytes());
    let key = Bytes::from_slice(e, owner.verifying_key().to_encoded_point(false).as_bytes());
    p.returns("k256", (&digest, &sig, u32::from(id.to_byte())), key);
    p.rejects("k256", (&digest, &sig, 7u32));
}

#[test]
fn protocol_permutations_pass_the_published_sdk_parameters_in_order() {
    type Matrix = PoseidonSponge<3, Bn254Fr>;
    type Diagonal = Poseidon2Sponge<3, Bn254Fr>;
    let p = Pair::new("sdkextras");
    let e = p.env();
    let state: Vec<U256> = vec![
        e,
        U256::from_u32(e, 0),
        U256::from_u32(e, 7),
        U256::from_u32(e, 5),
    ];
    let symbol = Bn254Fr::symbol();
    let (f, r) = (Matrix::ROUNDS_F, Matrix::ROUNDS_P);
    let matrix = Matrix::get_mds(e);
    let rounds = Matrix::get_rc(e);
    let expected = e.crypto_hazmat().poseidon_permutation(
        &state,
        symbol.clone(),
        3,
        5,
        f,
        r,
        &matrix,
        &rounds,
    );
    p.returns(
        "matrix",
        (&state, &symbol, f, r, &matrix, &rounds),
        expected,
    );
    let (f, r) = (Diagonal::ROUNDS_F, Diagonal::ROUNDS_P);
    let diag = Diagonal::get_m_diag(e);
    let rounds = Diagonal::get_rc(e);
    let expected =
        e.crypto_hazmat()
            .poseidon2_permutation(&state, symbol.clone(), 3, 5, f, r, &diag, &rounds);
    p.returns(
        "diagonal",
        (&state, &symbol, f, r, &diag, &rounds),
        expected,
    );
}
