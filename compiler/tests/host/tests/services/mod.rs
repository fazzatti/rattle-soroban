use super::support::*;
use soroban_sdk::{
    contractclient,
    testutils::{
        storage::{Instance, Persistent, Temporary},
        Address as _, AuthorizedFunction, Ledger,
    },
    vec,
    xdr::ToXdr,
    Address, Bytes, BytesN, Env, IntoVal, Symbol, Vec,
};
use std::sync::LazyLock;

#[contractclient(name = "LifecycleClient")]
pub trait Lifecycle {
    fn register(e: Env, owner: Address, nonce: BytesN<32>);
    fn clear(e: Env, owner: Address);
    fn extend(e: Env);
    fn limits(e: Env) -> (u32, u32, BytesN<32>);
    fn pick(e: Env, lo: u64, hi: u64) -> u64;
    fn mix(e: Env, items: Vec<u32>) -> Vec<u32>;
    fn draw(e: Env, n: u32) -> Bytes;
    fn random_id(e: Env, n: u32) -> BytesN<16>;
    fn encode(e: Env, owner: Address, amount: i128) -> Bytes;
    fn decode(e: Env, data: Bytes) -> (Address, i128);
    fn check(e: Env, key: BytesN<65>, digest: BytesN<32>, signature: BytesN<64>);
    fn recover(e: Env, digest: BytesN<32>, signature: BytesN<64>, recovery: u32) -> BytesN<65>;
}

fn deploy(e: &Env) -> Address {
    static WASM: LazyLock<std::vec::Vec<u8>> =
        LazyLock::new(|| checked(include_str!("../../../fixtures/lifecycle.rt")));
    e.ledger().set_min_persistent_entry_ttl(2000);
    e.ledger().set_min_temp_entry_ttl(100);
    e.ledger().set_max_entry_ttl(50000);
    e.register(WASM.as_slice(), ())
}

#[test]
fn temporary_requests_and_persistent_history_have_separate_ttls() {
    let e = environment();
    e.mock_all_auths();
    let who = Address::generate(&e);
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    let nonce = BytesN::from_array(&e, &[9; 32]);
    c.register(&who, &nonce);
    let temp = (Symbol::new(&e, "Request"), who.clone());
    let key = (Symbol::new(&e, "History"), who.clone());
    e.as_contract(&id, || {
        assert_eq!(e.storage().temporary().get_ttl(&temp), 5000);
        assert_eq!(e.storage().persistent().get_ttl(&key), 20000);
    });
    assert!(c.try_register(&who, &nonce).is_err());
    c.clear(&who);
    e.as_contract(&id, || {
        assert!(!e.storage().temporary().has(&temp));
        assert_eq!(e.storage().persistent().get::<_, u32>(&key), Some(1));
    });
}

#[test]
fn custom_authorization_uses_only_the_declared_arguments() {
    let e = environment();
    e.mock_all_auths();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    let who = Address::generate(&e);
    let nonce = BytesN::from_array(&e, &[14; 32]);
    c.register(&who, &nonce);
    let auth = e.auths();
    assert_eq!(auth.len(), 1);
    assert_eq!(auth[0].0, who);
    assert_eq!(
        auth[0].1.function,
        AuthorizedFunction::Contract((id, Symbol::new(&e, "register"), (nonce,).into_val(&e)))
    );
}

#[test]
fn the_guest_can_extend_its_own_instance_ttl() {
    let e = environment();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    c.extend();
    assert_eq!(
        e.as_contract(&id, || e.storage().instance().get_ttl()),
        25000
    );
}

#[test]
fn protocol_limits_and_the_network_id_match_the_host() {
    let e = environment();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    let (protocol, max, network) = c.limits();
    assert_eq!(protocol, e.ledger().get().protocol_version);
    assert_eq!(max, e.ledger().max_live_until_ledger());
    assert_eq!(network, e.ledger().network_id());
}

#[test]
fn inclusive_prng_ranges_accept_full_width_bounds_and_reject_reversed_limits() {
    let e = environment();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    assert_eq!(c.pick(&u64::MAX, &u64::MAX), u64::MAX);
    assert!((9..=39).contains(&c.pick(&9, &39)));
    assert!(c.try_pick(&10, &9).is_err());
}

#[test]
fn a_shuffled_vector_preserves_the_input_multiset() {
    let e = environment();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    let mut out: std::vec::Vec<u32> = c.mix(&vec![&e, 1, 1, 2, 3, 5]).iter().collect();
    out.sort();
    assert_eq!(out, [1, 1, 2, 3, 5]);
}

#[test]
fn generated_bytes_have_the_requested_length_and_respect_fixed_size_types() {
    let e = environment();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    assert_eq!(c.draw(&31).len(), 31);
    assert_eq!(c.random_id(&16).len(), 16);
    assert!(c.try_random_id(&17).is_err());
}

#[test]
fn typed_xdr_decoding_preserves_object_amounts_and_rejects_a_wrong_record() {
    let e = environment();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    let who = Address::generate(&e);
    let xdr = c.encode(&who, &i128::MAX);
    assert_eq!(xdr, (who.clone(), i128::MAX).to_xdr(&e));
    assert_eq!(c.decode(&xdr), (who.clone(), i128::MAX));
    assert!(c.try_decode(&(who, 3u32).to_xdr(&e)).is_err());
}

#[test]
fn a_valid_es256_signature_is_accepted_only_on_the_signed_digest() {
    use p256::ecdsa::{signature::hazmat::PrehashSigner, Signature, SigningKey};
    let e = environment();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    let signer = SigningKey::from_slice(&[19; 32]).unwrap();
    let key = BytesN::from_array(
        &e,
        signer
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes()
            .try_into()
            .unwrap(),
    );
    let digest = [0x5au8; 32];
    let sig: Signature = signer.sign_prehash(&digest).unwrap();
    let bytes = BytesN::from_array(&e, &sig.normalize_s().unwrap_or(sig).to_bytes().into());
    c.check(&key, &BytesN::from_array(&e, &digest), &bytes);
    assert!(c
        .try_check(&key, &BytesN::from_array(&e, &[1; 32]), &bytes)
        .is_err());
}

#[test]
fn the_stellar_recovery_host_returns_the_signers_uncompressed_key() {
    use k256::ecdsa::SigningKey;
    let e = environment();
    let id = deploy(&e);
    let c = LifecycleClient::new(&e, &id);
    let signer = SigningKey::from_slice(&[11; 32]).unwrap();
    let digest = [0x19u8; 32];
    let (sig, recovery) = signer.sign_prehash_recoverable(&digest).unwrap();
    let key = c.recover(
        &BytesN::from_array(&e, &digest),
        &BytesN::from_array(&e, &sig.to_bytes().into()),
        &u32::from(recovery.to_byte()),
    );
    assert_eq!(
        key.to_array().as_slice(),
        signer.verifying_key().to_encoded_point(false).as_bytes()
    );
}

#[contractclient(name = "AllocationClient")]
pub trait Allocation {
    fn allocate(e: Env, entries: soroban_sdk::Map<Address, i128>);
    fn balance(e: Env, user: Address) -> i128;
    fn count(e: Env, items: Vec<Address>) -> u32;
    fn byte_sum(e: Env, items: BytesN<4>) -> u32;
}

fn allocations(e: &Env) -> Address {
    static WASM: LazyLock<std::vec::Vec<u8>> =
        LazyLock::new(|| checked(include_str!("../../../fixtures/iteration.rt")));
    e.register(WASM.as_slice(), ())
}

#[test]
fn the_map_entries_reach_their_own_cells_regardless_of_insertion_order() {
    let e = environment();
    let id = allocations(&e);
    let c = AllocationClient::new(&e, &id);
    let a = Address::generate(&e);
    let b = Address::generate(&e);
    c.allocate(&soroban_sdk::map![
        &e,
        (b.clone(), 37i128),
        (a.clone(), 19i128)
    ]);
    assert_eq!(c.balance(&a), 19);
    assert_eq!(c.balance(&b), 37);
    assert!(c
        .try_allocate(&soroban_sdk::map![
            &e,
            (a.clone(), 15i128),
            (b.clone(), 0i128)
        ])
        .is_err());
    assert_eq!(c.balance(&a), 19);
    assert_eq!(c.balance(&b), 37);
}

#[test]
fn the_vector_iterator_rejects_inputs_above_the_bound() {
    let e = environment();
    let id = allocations(&e);
    let c = AllocationClient::new(&e, &id);
    let who = Address::generate(&e);
    let mut v = vec![&e, who.clone()];
    assert_eq!(c.count(&v), 1);
    v.append(&v.clone());
    v.append(&v.clone());
    v.append(&v.clone());
    assert_eq!(c.count(&v), 8);
    v.push_back(who);
    assert!(c.try_count(&v).is_err());
}

#[test]
fn byte_iteration_reads_small_unsigned_values_including_255() {
    let e = environment();
    let id = allocations(&e);
    let c = AllocationClient::new(&e, &id);
    assert_eq!(c.byte_sum(&BytesN::from_array(&e, &[0, 1, 128, 255])), 384);
}
