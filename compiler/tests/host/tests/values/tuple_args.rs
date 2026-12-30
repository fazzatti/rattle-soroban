//! Compile the same source through the SDK and direct compiler. Inspect
//! the encoded arguments independently of the tuple conversion being tested.
mod guest {
    include!(concat!(env!("OUT_DIR"), "/values/tuple_args/guest.rs"));
}
use guest::{TupleArgs, TupleArgsClient};
use rattle_soroban::compile_unverified;
use soroban_sdk::{testutils::EnvTestConfig, xdr::ToXdr, Bytes, Env, IntoVal, String, Val, Vec};

#[test]
fn typed_tuple_arguments_match_the_sdk_in_both_conversion_targets() {
    let source = include_str!("tuple_args/guest.rt");
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    for id in [
        e.register(TupleArgs, ()),
        e.register(module.wasm.as_slice(), ()),
    ] {
        let c = TupleArgsClient::new(&e, &id);
        let stored = || e.as_contract(&id, || e.storage().instance().get::<_, u32>(&1u32));
        assert_eq!(stored(), None);
        for (n, end) in [(0u32, 0u32), (0xC3A9_00FF, 2), (u32::MAX, 4)] {
            let bytes = n.to_be_bytes();
            let expected: Vec<Val> = Vec::from_array(
                &e,
                [
                    0u32.into_val(&e),
                    Bytes::from_array(&e, &bytes).to_val(),
                    Bytes::from_slice(&e, &bytes[..end as usize]).to_val(),
                    String::from_str(&e, "é").to_val(),
                    12u32.into_val(&e),
                ],
            );
            let xdr = expected.to_xdr(&e);
            assert_eq!(c.literal(&n, &end).to_xdr(&e), xdr);
            assert_eq!(stored(), Some(n));
            assert_eq!(c.named(&n, &end).to_xdr(&e), xdr);
            assert_eq!(c.raw(&n, &end).to_xdr(&e), xdr);
            let (args, raw) = c.checked(&n, &end);
            assert_eq!(args.to_xdr(&e), xdr);
            assert_eq!(raw.to_xdr(&e), xdr);
        }
        for bad in [5, u32::MAX] {
            assert!(c.try_literal(&42, &bad).is_err());
            assert_eq!(stored(), Some(u32::MAX));
        }
    }
}
