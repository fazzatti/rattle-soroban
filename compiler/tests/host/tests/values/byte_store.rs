//! Run the same SDK source natively and as direct Wasm. Observe the
//! underlying ledger words separately from the contract's typed getter.
#[path = "byte_store/guest.rs"]
mod guest;

use guest::{ByteStore, ByteStoreClient};
use rattle_soroban::compile_unverified;
use soroban_sdk::{testutils::EnvTestConfig, xdr::ToXdr, Address, Bytes, BytesN, Env, Val};

fn ledger(e: &Env, id: &Address, key: &BytesN<2>) -> (Option<Bytes>, Option<Bytes>) {
    e.as_contract(id, || {
        let p = e.storage().persistent();
        let row: Option<Val> = p.get(key);
        let mark: Option<Val> = e.storage().instance().get(&9u32);
        (row.map(|v| v.to_xdr(e)), mark.map(|v| v.to_xdr(e)))
    })
}

#[test]
fn checked_arrays_share_bytes_keys_and_preserve_error_and_trap_semantics() {
    let source = concat!("#![no_std]\n", include_str!("byte_store/guest.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let native = e.register(ByteStore, ());
    let compiled = e.register(module.wasm.as_slice(), ());
    let key = BytesN::from_array(&e, &[0, 255]);
    let other = BytesN::from_array(&e, &[0, 254]);
    let fixed = |a: [u8; 4]| BytesN::from_array(&e, &a);
    let encoded = |a: [u8; 4]| Some(Bytes::from_array(&e, &a).to_xdr(&e));
    let exercise = |id: &Address| {
        let c = ByteStoreClient::new(&e, id);
        assert_eq!(c.seed(), fixed([1, 2, 3, 4]));
        assert_eq!(c.read(&key), None);
        assert_eq!(ledger(&e, id, &key), (None, None));

        // The fallback runs on hits and misses, always after the lookup.
        assert_eq!(c.eager(&other), fixed([8; 4]));
        assert_eq!(c.read(&other), Some(fixed([9; 4])));
        assert_eq!(c.advance(&key), fixed([0, 1, 0, 0]));
        assert_eq!(c.eager(&key), fixed([0, 1, 0, 0]));
        assert_eq!(c.advance(&key), fixed([9, 10, 9, 9]));

        // A handled Err skips only try_update's set. The callback's
        // own independent write remains visible.
        assert!(!c.revise(&key, &false));
        let updated = [9, 10, 10, 9];
        assert_eq!(
            ledger(&e, id, &key),
            (encoded([9, 10, 9, 9]), encoded(updated))
        );
        assert!(c.revise(&key, &true));
        let before = ledger(&e, id, &key);
        assert_eq!(before, (encoded(updated), encoded(updated)));

        // A malformed stored value aborts the entire invocation even
        // when the caller tests only is_some. Both writes roll back.
        for raw in [
            Bytes::from_array(&e, &[1, 2, 3]).to_val(),
            Bytes::from_array(&e, &[1, 2, 3, 4, 5]).to_val(),
            Val::from_u32(4).to_val(),
            Val::from_void().to_val(),
        ] {
            assert!(c.try_replace(&key, &raw).is_err());
            assert_eq!(ledger(&e, id, &key), before);
            assert_eq!(c.read(&key), Some(fixed(updated)));
        }
        let valid = Bytes::from_array(&e, &[0, 255, 0, 255]);
        assert!(c.replace(&key, &valid.to_val()));
        assert_eq!(c.read(&key), Some(fixed([0, 255, 0, 255])));
        assert_eq!(c.advance(&key), fixed([0, 0, 0, 255]));
        assert_eq!(c.read(&other), Some(fixed([9; 4])));
        let after = ledger(&e, id, &key);
        assert_eq!(after, (encoded([0, 0, 0, 255]), encoded([255; 4])));
        after
    };
    assert_eq!(exercise(&native), exercise(&compiled));
}

#[test]
fn an_optional_array_has_separate_absent_void_and_bytes_states() {
    let source = concat!("#![no_std]\n", include_str!("byte_store/guest.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let native = e.register(ByteStore, ());
    let compiled = e.register(module.wasm.as_slice(), ());
    let void = Val::from_void().to_val();
    let empty = Some(void.to_xdr(&e));
    let encoded = |a: [u8; 4]| Some(Bytes::from_array(&e, &a).to_xdr(&e));
    let exercise = |id: &Address| {
        let c = ByteStoreClient::new(&e, id);
        let state = || {
            let raw = e.as_contract(id, || e.storage().temporary().get::<_, Val>(&7u32));
            (c.optional(), raw.map(|v| v.to_xdr(&e)))
        };
        assert_eq!(state(), (0, None));
        assert!(!c.cycle());
        assert_eq!(state(), (1, empty.clone()));
        assert!(c.cycle());
        assert_eq!(state(), (7, encoded([5, 6, 7, 8])));
        assert!(!c.revise_optional(&false));
        assert_eq!(state(), (7, encoded([5, 6, 7, 8])));
        // Ok(None) is a successful write of Void, never a deletion.
        assert!(c.revise_optional(&true));
        assert_eq!(state(), (1, empty.clone()));
        assert!(c.revise_optional(&true));
        assert_eq!(state(), (10, encoded([8; 4])));

        assert!(!c.stage(&None));
        assert_eq!(state(), (1, empty.clone()));
        let input = [255, 0, 1, 2];
        assert!(c.stage(&Some(BytesN::from_array(&e, &input))));
        assert_eq!(state(), (257, encoded(input)));
        for wrong in [
            Bytes::from_array(&e, &[3, 4, 5]).to_val(),
            Bytes::from_array(&e, &[3, 4, 5, 6, 7]).to_val(),
            Val::from_u32(0).to_val(),
        ] {
            assert!(c.try_replace_optional(&wrong).is_err());
            assert_eq!(state(), (257, encoded(input)));
        }
        assert!(!c.replace_optional(&void));
        assert_eq!(state(), (1, empty.clone()));
        assert!(c.replace_optional(&Bytes::from_array(&e, &[0; 4]).to_val()));
        let after = state();
        assert_eq!(after, (2, encoded([0; 4])));
        after
    };
    assert_eq!(exercise(&native), exercise(&compiled));
}
