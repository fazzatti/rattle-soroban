//! Run a single guest through native SDK macros and the direct compiler.
mod guest {
    include!(concat!(env!("OUT_DIR"), "/values/optional_inputs/guest.rs"));
}
use guest::{OptionalInputs, OptionalInputsClient};
use rattle_soroban::compile_unverified;
use soroban_sdk::{testutils::EnvTestConfig, xdr::ToXdr, Bytes, Env, String, Val};

#[test]
fn borrowed_optional_inputs_preserve_absence_and_wire_tags() {
    let source = include_str!("optional_inputs/guest.rt");
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let n = 0xC3A9_00FFu32;
    let data = n.to_be_bytes();
    let void = Val::from_void().to_val().to_xdr(&e);
    for id in [
        e.register(OptionalInputs, ()),
        e.register(module.wasm.as_slice(), ()),
    ] {
        let c = OptionalInputsClient::new(&e, &id);
        let ledger = || {
            e.as_contract(&id, || {
                let s = e.storage().instance();
                [1u32, 2].map(|k| s.get::<_, Val>(&k).map(|v| v.to_xdr(&e)))
            })
        };
        assert_eq!(ledger(), [None, None]);
        let (a, b, row) = c.encode(&n, &u32::MAX, &false);
        assert_eq!(
            (a.to_xdr(&e), b.to_xdr(&e), row),
            (void.clone(), void.clone(), void.clone())
        );
        assert_eq!(c.write(&n, &u32::MAX, &false), (void.clone(), void.clone()));
        let missing = [Some(void.clone()), Some(void.clone())];
        assert_eq!(ledger(), missing);
        assert!(c.try_write(&n, &5, &true).is_err());
        assert_eq!(ledger(), missing);
        for end in [0u32, 2, 4] {
            let title = String::from_str(&e, "é");
            let bytes = Bytes::from_slice(&e, &data[..end as usize]);
            let (a, b, row) = c.encode(&n, &end, &true);
            assert_eq!(a.to_xdr(&e), title.clone().to_xdr(&e));
            assert_eq!(b.to_xdr(&e), bytes.clone().to_xdr(&e));
            assert_eq!(row, (title, -7i32, 7u32, bytes.clone()).to_xdr(&e));
            let expected = (String::from_str(&e, "").to_xdr(&e), bytes.to_xdr(&e));
            assert_eq!(c.write(&n, &end, &true), expected);
            assert_eq!(ledger(), [Some(expected.0), Some(expected.1)]);
        }
        assert!(c.try_encode(&n, &5, &true).is_err());
    }
}
