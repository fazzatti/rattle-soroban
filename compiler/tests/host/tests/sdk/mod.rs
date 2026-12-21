//! Test the SDK-shaped API on a real Soroban host. The same source is
//! also compiled with SDK macros for an independent check of wire values.
mod releases;
pub mod reference {
    include!(concat!(env!("OUT_DIR"), "/sdk_storage.rs"));
}

use super::support::*;
use reference::RecordClient;
use soroban_sdk::{
    map, symbol_short,
    testutils::{
        storage::{Instance, Persistent, Temporary},
        Address as _, Events as _,
    },
    vec, Address, Bytes, Env, Symbol,
};
use std::sync::LazyLock;

static WASM: LazyLock<Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../fixtures/sdk_storage.rt")));

fn deploy(e: &Env) -> Address {
    e.register(WASM.as_slice(), ())
}

#[test]
fn scalar_and_enum_keys_stay_distinct_in_their_respective_domains() {
    let e = environment();
    let id = deploy(&e);
    let client = RecordClient::new(&e, &id);
    client.distinguish(&45);
    e.as_contract(&id, || {
        let s = e.storage();
        let key = symbol_short!("Count");
        assert_eq!(s.instance().get::<_, u32>(&key), Some(45));
        assert_eq!(s.instance().get::<_, bool>(&(key.clone(),)), Some(true));
        assert_eq!(s.temporary().get::<_, u64>(&key), Some(0));
        assert_eq!(s.temporary().get_ttl(&key), 5000);
        assert!(!s.persistent().has(&key));
    });
}

#[test]
fn sdk_tuple_payloads_and_separate_fields_have_distinct_keys() {
    let e = environment();
    let id = deploy(&e);
    let client = RecordClient::new(&e, &id);
    let who = Address::generate(&e);
    client.save(&who, &2, &-50);
    e.as_contract(&id, || {
        let s = e.storage().persistent();
        let flat = (symbol_short!("Pair"), &who, 2u32);
        let nested = (symbol_short!("Nested"), (&who, 2u32));
        assert_eq!(s.get::<_, i128>(&flat), Some(-50));
        assert_eq!(s.get_ttl(&flat), 25000);
        assert_eq!(s.get::<_, bool>(&nested), Some(false));
        assert!(!s.has(&(symbol_short!("Pair"), (&who, 2u32))));
        assert!(!s.has(&(symbol_short!("Nested"), &who, 2u32)));
    });
}

#[test]
fn default_event_topic_and_map_match_the_sdk_despite_reordered_fields() {
    let e = environment();
    let id = deploy(&e);
    let native = e.register(reference::Record, ());
    let who = Address::generate(&e);
    RecordClient::new(&e, &id).save(&who, &3, &28);
    let guest = e.events().all().filter_by_contract(&id);
    RecordClient::new(&e, &native).save(&who, &3, &28);
    let reference = e.events().all().filter_by_contract(&native);
    assert_eq!(guest.events().len(), 1);
    assert_eq!(guest.events()[0].body, reference.events()[0].body);
}

#[test]
fn an_update_reads_the_saved_payload_and_writes_only_the_selected_entry() {
    let e = environment();
    let id = deploy(&e);
    let client = RecordClient::new(&e, &id);
    let who = Address::generate(&e);
    assert_eq!(client.bump(&who, &1), 1);
    assert_eq!(client.bump(&who, &2), 1);
    assert_eq!(client.bump(&who, &1), 2);
    client.save(&who, &2, &-2);
    assert_eq!(client.bump(&who, &2), -1);
    assert_eq!(client.bump(&who, &1), 3);
}

#[test]
fn a_failed_update_keeps_the_original_entry_and_the_callbacks_own_effects() {
    let e = environment();
    let id = deploy(&e);
    let client = RecordClient::new(&e, &id);
    client.distinguish(&20);
    assert!(!client.attempt(&false));
    e.as_contract(&id, || {
        let s = e.storage().instance();
        assert_eq!(s.get::<_, u32>(&symbol_short!("Count")), Some(20));
        assert_eq!(s.get::<_, u32>(&symbol_short!("Tries")), Some(1));
    });
}

#[test]
fn a_successful_try_update_stores_the_return_value_once() {
    let e = environment();
    let id = deploy(&e);
    let client = RecordClient::new(&e, &id);
    assert!(client.attempt(&true));
    e.as_contract(&id, || {
        let s = e.storage().instance();
        assert_eq!(s.get::<_, u32>(&symbol_short!("Count")), Some(9));
        assert_eq!(s.get::<_, u32>(&symbol_short!("Tries")), Some(1));
    });
}

#[test]
fn the_instance_and_its_code_can_extend_their_lifetime() {
    let e = environment();
    let id = deploy(&e);
    let client = RecordClient::new(&e, &id);
    assert_eq!(client.maximum(), e.storage().max_ttl());
    client.extend();
    assert_eq!(
        e.as_contract(&id, || e.storage().instance().get_ttl()),
        40000
    );
}

#[test]
fn in_place_mutations_preserve_clones_and_ignore_missing_removals() {
    let e = environment();
    let id = deploy(&e);
    let native = e.register(reference::Record, ());
    let actual = RecordClient::new(&e, &id).arrays(&0x1ff);
    assert_eq!(actual, RecordClient::new(&e, &native).arrays(&0x1ff));
    assert_eq!(actual.0, vec![&e, 5u32, 10u32]);
    assert_eq!(actual.1, vec![&e, 10u32, 511u32]);
    assert_eq!(actual.2, map![&e, (2u32, false)]);
    assert_eq!(actual.3, Bytes::from_slice(&e, &[255]));
}

#[test]
fn a_malformed_value_cannot_be_used_as_a_counter() {
    let e = environment();
    let id = deploy(&e);
    let who = Address::generate(&e);
    let key = (Symbol::new(&e, "Pair"), &who, 7u32);
    e.as_contract(&id, || e.storage().persistent().set(&key, &true));
    let c = RecordClient::new(&e, &id);
    assert!(c.try_bump(&who, &7).is_err());
    assert_eq!(
        e.as_contract(&id, || e.storage().persistent().get::<_, bool>(&key)),
        Some(true)
    );
}
