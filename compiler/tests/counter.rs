//! Keep the numeric front end compatible with the original instance layout.
//! The SDK host suite runs the current counter against both generations of state.
mod support;

use std::{fs, sync::LazyLock};
use support::{case::Case, load, tagged, Ledger, COUNT};
use wasmi::{Instance, Store};

fn counter() -> (Instance, Store<Ledger>) {
    static WASM: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let case = Case::new();
        let source = include_str!("fixtures/legacy/counter.rt");
        case.build(source, &["--verify"], None);
        fs::read(case.out()).unwrap()
    });
    load(&WASM, COUNT)
}

#[test]
fn empty_counter_reads_zero_without_creating_a_value() {
    let (instance, mut store) = counter();
    let get = instance.get_typed_func::<(), i64>(&store, "get").unwrap();
    assert_eq!(get.call(&mut store, ()).unwrap(), tagged(0));
    assert_eq!(store.data().value, None);
    assert_eq!(store.data().writes, 0);
}

#[test]
fn increments_persist_and_write_once_per_call() {
    let (instance, mut store) = counter();
    let increment = instance
        .get_typed_func::<(), i64>(&store, "increment")
        .unwrap();
    let get = instance.get_typed_func::<(), i64>(&store, "get").unwrap();
    assert_eq!(increment.call(&mut store, ()).unwrap(), tagged(1));
    assert_eq!(store.data().writes, 1);
    assert_eq!(increment.call(&mut store, ()).unwrap(), tagged(2));
    assert_eq!(get.call(&mut store, ()).unwrap(), tagged(2));
    assert_eq!(store.data().value, Some(tagged(2)));
    assert_eq!(store.data().writes, 2);
}

#[test]
fn increment_reaches_max_then_traps_without_writing() {
    let (instance, mut store) = counter();
    let increment = instance
        .get_typed_func::<(), i64>(&store, "increment")
        .unwrap();
    let get = instance.get_typed_func::<(), i64>(&store, "get").unwrap();
    store.data_mut().value = Some(tagged(u32::MAX - 1));
    assert_eq!(increment.call(&mut store, ()).unwrap(), tagged(u32::MAX));
    assert_eq!(get.call(&mut store, ()).unwrap(), tagged(u32::MAX));
    assert!(increment.call(&mut store, ()).is_err());
    assert_eq!(store.data().value, Some(tagged(u32::MAX)));
    assert_eq!(store.data().writes, 1);
}

#[test]
fn malformed_storage_traps_before_any_write() {
    let (instance, mut store) = counter();
    let get = instance.get_typed_func::<(), i64>(&store, "get").unwrap();
    let increment = instance
        .get_typed_func::<(), i64>(&store, "increment")
        .unwrap();
    store.data_mut().value = Some(1); // Bool(true)
    assert!(get.call(&mut store, ()).is_err());
    assert!(increment.call(&mut store, ()).is_err());
    assert_eq!(store.data().value, Some(1));
    assert_eq!(store.data().writes, 0);
}

#[test]
fn failed_increment_explains_the_first_call_on_empty_storage() {
    let case = Case::new();
    let source = include_str!("../../examples/verified-counter/counter.rt");
    let wrong = source.replace("let next = count + 1;", "let next = count + 2;");
    let error = case.build(
        &wrong,
        &["--verify", "--smt-dir", "proof"],
        Some("✗ increment"),
    );
    assert_eq!(
        error,
        "  ✗ increment             Verification failed

    Line 32   ensures { result == old(instance[COUNT]).unwrap_or(0) + 1 }

    Counterexample
      Initial count    0 (absent)
      Expected result  1
      Actual result    2
      Final count      2
      Writes           1

Build failed. No new Wasm written.
"
    );
    assert!(!case.out().exists());
    assert!(!case.0.join("proof").exists());
}

const OWNER_ADDRESS: i64 = (4_i64 << 32) | 77;
const INCREMENT_TOPIC: i64 = 1_499_291_765_523_151_118; // "Increment"

fn deployed_counter() -> (Instance, Store<Ledger>) {
    let (instance, mut store) = counter();
    let init = instance
        .get_typed_func::<i64, i64>(&store, "__constructor")
        .unwrap();
    assert_eq!(init.call(&mut store, OWNER_ADDRESS).unwrap(), 2);
    assert_eq!(store.data().owner, Some(OWNER_ADDRESS));
    assert_eq!(store.data().writes, 1);
    (instance, store)
}

#[test]
fn constructor_rejects_a_number_in_place_of_an_address() {
    let (instance, mut store) = counter();
    let init = instance
        .get_typed_func::<i64, i64>(&store, "__constructor")
        .unwrap();
    assert!(init.call(&mut store, tagged(4)).is_err());
    assert_eq!(store.data(), &Ledger::default());
}

#[test]
fn owner_increments_the_guarded_value_and_publishes_the_new_count() {
    let (instance, mut store) = deployed_counter();
    let get = instance
        .get_typed_func::<(), i64>(&store, "restricted_get")
        .unwrap();
    let increment = instance
        .get_typed_func::<(), i64>(&store, "restricted_increment")
        .unwrap();
    assert_eq!(get.call(&mut store, ()).unwrap(), tagged(0));
    store.data_mut().signer = Some(OWNER_ADDRESS);
    assert_eq!(increment.call(&mut store, ()).unwrap(), tagged(1));
    assert_eq!(increment.call(&mut store, ()).unwrap(), tagged(2));
    assert_eq!(get.call(&mut store, ()).unwrap(), tagged(2));
    assert_eq!(store.data().owner, Some(OWNER_ADDRESS));
    assert_eq!(store.data().value, None);
    assert_eq!(store.data().writes, 3);
    assert_eq!(store.data().auth_calls, [OWNER_ADDRESS, OWNER_ADDRESS]);
    assert_eq!(
        store.data().events,
        [(INCREMENT_TOPIC, tagged(1)), (INCREMENT_TOPIC, tagged(2))]
    );
}

#[test]
fn a_different_signer_cannot_write_or_emit() {
    let (instance, mut store) = deployed_counter();
    store.data_mut().signer = Some((6_i64 << 32) | 77);
    let increment = instance
        .get_typed_func::<(), i64>(&store, "restricted_increment")
        .unwrap();
    let error = increment.call(&mut store, ()).unwrap_err();
    assert!(error.to_string().contains("owner did not authorize"));
    assert_eq!(store.data().auth_calls, [OWNER_ADDRESS]);
    assert_eq!(store.data().guarded, None);
    assert_eq!(store.data().writes, 1);
    assert!(store.data().events.is_empty());
}

#[test]
fn a_missing_owner_cannot_be_claimed_by_the_caller() {
    let (instance, mut store) = counter();
    store.data_mut().signer = Some(OWNER_ADDRESS);
    let increment = instance
        .get_typed_func::<(), i64>(&store, "restricted_increment")
        .unwrap();
    assert!(increment.call(&mut store, ()).is_err());
    assert_eq!(store.data().owner, None);
    assert_eq!(store.data().writes, 0);
    assert!(store.data().events.is_empty());
}

#[test]
fn a_public_increment_cannot_change_the_guarded_value() {
    let (instance, mut store) = deployed_counter();
    let increment = instance
        .get_typed_func::<(), i64>(&store, "increment")
        .unwrap();
    let guarded = instance
        .get_typed_func::<(), i64>(&store, "restricted_get")
        .unwrap();
    assert_eq!(increment.call(&mut store, ()).unwrap(), tagged(1));
    assert_eq!(guarded.call(&mut store, ()).unwrap(), tagged(0));
    assert_eq!(store.data().owner, Some(OWNER_ADDRESS));
    assert!(store.data().auth_calls.is_empty());
    assert!(store.data().events.is_empty());
}

#[test]
fn guarded_overflow_traps_before_writing_or_publishing() {
    let (instance, mut store) = deployed_counter();
    store.data_mut().signer = Some(OWNER_ADDRESS);
    store.data_mut().guarded = Some(tagged(u32::MAX));
    let increment = instance
        .get_typed_func::<(), i64>(&store, "restricted_increment")
        .unwrap();
    assert!(increment.call(&mut store, ()).is_err());
    assert_eq!(store.data().writes, 1);
    assert_eq!(store.data().guarded, Some(tagged(u32::MAX)));
    assert!(store.data().events.is_empty());
}
