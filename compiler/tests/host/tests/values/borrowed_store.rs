//! Check the guest's typed reads and independently inspect all three
//! raw ledger values after successful writes and rolled-back invocations.
#[path = "borrowed_store/guest.rs"]
mod guest;

use guest::{BorrowedStore, BorrowedStoreClient};
use rattle_soroban::compile_unverified;
use soroban_sdk::{
    testutils::EnvTestConfig, xdr::ToXdr, Address, Bytes, BytesN, Env, IntoVal, String, Val,
};

fn ledger(e: &Env, id: &Address) -> [Option<Bytes>; 3] {
    e.as_contract(id, || {
        let s = e.storage();
        [
            s.instance().get::<_, Val>(&1u32),
            s.temporary().get::<_, Val>(&2u32),
            s.persistent().get::<_, Val>(&3u32),
        ]
        .map(|entry| entry.map(|v| v.to_xdr(e)))
    })
}

#[test]
fn borrowed_text_and_slice_values_round_trip_with_distinct_ledger_tags() {
    let source = concat!("#![no_std]\n", include_str!("borrowed_store/guest.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let native = e.register(BorrowedStore, ());
    let compiled = e.register(module.wasm.as_slice(), ());
    let data = [0u8, 195, 169, 0, 255];
    let input = BytesN::from_array(&e, &data);
    let exercise = |id: &Address| {
        let c = BorrowedStoreClient::new(&e, id);
        assert_eq!(ledger(&e, id), [None, None, None]);
        // Include an empty slice, identical UTF-8 octets under distinct
        // tags, and arbitrary binary data with a NUL and invalid UTF-8.
        for (end, second) in [(1, true), (3, false), (5, false)] {
            let title = String::from_str(&e, if second { "xy" } else { "é" });
            let bytes = Bytes::from_slice(&e, &data[1..end as usize]);
            assert_eq!(c.save(&input, &end, &second), 12);
            assert_eq!(c.read(), (title.clone(), bytes.clone(), 17));
            assert_eq!(
                ledger(&e, id),
                [
                    Some(title.clone().to_xdr(&e)),
                    Some(bytes.clone().to_xdr(&e)),
                    Some((title, (bytes, 17u32)).to_xdr(&e)),
                ]
            );
        }
        let before = ledger(&e, id);
        for bad in [0, 6, u32::MAX] {
            assert!(c.try_save(&input, &bad, &true).is_err());
            assert_eq!(ledger(&e, id), before);
        }
        assert!(c.try_mistake().is_err());
        assert_eq!(ledger(&e, id), before);
        c.read()
    };
    assert_eq!(exercise(&native), exercise(&compiled));
}

#[test]
fn void_empty_and_present_inputs_and_tuple_width_checks_match_the_sdk() {
    let source = concat!("#![no_std]\n", include_str!("borrowed_store/guest.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let native = e.register(BorrowedStore, ());
    let compiled = e.register(module.wasm.as_slice(), ());
    let exercise = |id: &Address| {
        let c = BorrowedStoreClient::new(&e, id);
        assert_eq!(c.stage(&0), (0, 0));
        assert_eq!(ledger(&e, id), [None, None, None]);
        let void = Some(Val::from_void().to_val().to_xdr(&e));
        assert_eq!(c.stage(&1), (1, 1));
        assert_eq!(ledger(&e, id), [void.clone(), void, None]);
        for (mode, text) in [(2, ""), (3, "é")] {
            let n = 2 + text.len() as u32;
            assert_eq!(c.stage(&mode), (n, n));
            assert_eq!(
                ledger(&e, id),
                [
                    Some(String::from_str(&e, text).to_xdr(&e)),
                    Some(Bytes::from_slice(&e, text.as_bytes()).to_xdr(&e)),
                    None,
                ]
            );
        }
        let input = BytesN::from_array(&e, &[0, 255, 2, 3]);
        let updated = BytesN::from_array(&e, &[0, 0, 2, 3]);
        assert_eq!(c.packet(&input, &false), (input.clone(), 7));
        assert_eq!(ledger(&e, id)[2], Some((input.clone(), 7u32).to_xdr(&e)));
        assert_eq!(c.packet(&input, &true), (updated.clone(), 8));
        let before = ledger(&e, id);
        assert_eq!(before[2], Some((updated, 8u32).to_xdr(&e)));
        // The lookup checks the tuple even when the caller discards its
        // payload. Every failed replacement rolls both writes back.
        for raw in [
            (Bytes::from_array(&e, &[1, 2, 3]), 7u32).into_val(&e),
            (Bytes::from_array(&e, &[1, 2, 3, 4, 5]), 7u32).into_val(&e),
            (7u32, 7u32).into_val(&e),
            (input.clone(), 7i32).into_val(&e),
            (input.clone(),).into_val(&e),
        ] {
            assert!(c.try_replace(&raw).is_err());
            assert_eq!(ledger(&e, id), before);
        }
        assert!(c.replace(&(input, 9u32).into_val(&e)));
        ledger(&e, id)
    };
    assert_eq!(exercise(&native), exercise(&compiled));
}
