//! Compile one contract with the pinned SDK and the direct frontend.
//! Compare the encoded containers before a typed getter can hide extra tags.
#[path = "wire/constructor_args.rs"]
mod constructor_args;
#[path = "wire/deployment.rs"]
mod deployment;
#[path = "wire/extensions.rs"]
mod extensions;
#[path = "wire/guest.rs"]
mod guest;
#[path = "wire/owned.rs"]
mod owned;
#[path = "wire/private_values.rs"]
mod private_values;
#[path = "wire/quantity.rs"]
mod quantity;

use guest::{WireProbe, WireProbeClient};
use rattle_soroban::{compile, compile_unverified, verifier::verify};
use soroban_sdk::{
    map, testutils::EnvTestConfig, vec, xdr::ToXdr, Bytes, Env, Error, IntoVal, Symbol, Val,
};

#[test]
fn inferred_sdk_collections_erase_private_presence_bits() {
    let source = concat!("#![no_std]\n", include_str!("wire/guest.rs"));
    // Bind the checks to the exact same guest that drives both clients.
    let mut checked = source.to_owned();
    for (method, rules) in [
        (
            "local",
            "reads {} ensures { result.0 && result.1 && result.2 == raw.is_void() }",
        ),
        ("encode", "reads {} ensures { result.4 == raw.is_void() }"),
        (
            "roundtrip",
            "reads { instance[17u32] } modifies { instance[17u32] }",
        ),
        (
            "updates",
            "reads { instance[13u32] } modifies { instance[13u32] } ensures { result.4 == 2 }",
        ),
    ] {
        let start = checked.find(&format!("pub fn {method}(")).unwrap();
        let body = start + checked[start..].find('{').unwrap();
        checked.insert_str(body, &format!("{rules} "));
    }
    let module = compile(&checked, true).unwrap();
    assert_eq!(module.wasm, compile_unverified(source).unwrap().wasm);
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(WireProbe, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = WireProbeClient::new(&e, &sdk_id);
    let wasm = WireProbeClient::new(&e, &wasm_id);
    for raw in [
        Val::from_void().to_val(),
        Val::from_u32(37).to_val(),
        Bytes::from_slice(&e, b"present").to_val(),
        Error::from_contract_error(7).to_val(),
    ] {
        let local = sdk.local(&raw);
        assert!(local.0 && local.1);
        assert_eq!(local.2, raw.is_void());
        assert_eq!(
            local.3.to_xdr(&e),
            vec![&e, raw, Val::from_void().to_val()].to_xdr(&e)
        );
        assert_eq!(wasm.local(&raw).to_xdr(&e), local.to_xdr(&e));

        let expected = sdk.encode(&raw);
        let actual = wasm.encode(&raw);
        let values = vec![&e, raw];
        assert_eq!(expected.0.to_xdr(&e), values.clone().to_xdr(&e));
        assert_eq!(expected.1.to_xdr(&e), values.clone().to_xdr(&e));
        assert_eq!(expected.2.to_xdr(&e), vec![&e, values].to_xdr(&e));
        assert_eq!(expected.3.to_xdr(&e), expected.0.to_xdr(&e));
        assert_eq!(actual.3.to_xdr(&e), expected.3.to_xdr(&e), "explicit Vec");
        assert_eq!(actual.0.to_xdr(&e), expected.0.to_xdr(&e), "inferred Vec");
        assert_eq!(actual.1.to_xdr(&e), expected.1.to_xdr(&e), "inferred Map");
        assert_eq!(actual.2.to_xdr(&e), expected.2.to_xdr(&e), "nested tuple");

        assert_eq!(expected.4, raw.is_void());
        assert_eq!(actual.4, expected.4);

        let pair = sdk.roundtrip(&raw);
        let wire = ((raw,), 5u32).to_xdr(&e);
        assert_eq!(pair.0.to_xdr(&e), wire);
        assert_eq!(pair.1.to_xdr(&e), wire);
        assert_eq!(wasm.roundtrip(&raw).to_xdr(&e), pair.to_xdr(&e));

        // The instance read must return the edited vector. None and
        // Some(Void) are one Map key, so the final insertion wins.
        let expected = sdk.updates(&raw);
        let actual = wasm.updates(&raw);
        let void = Val::from_void().to_val();
        assert_eq!(expected.0.to_xdr(&e), vec![&e, raw, raw].to_xdr(&e));
        assert_eq!(
            expected.1.to_xdr(&e),
            map![&e, (3u32, raw), (9u32, raw)].to_xdr(&e)
        );
        assert_eq!(
            expected.2.to_xdr(&e),
            map![&e, (raw, 3u32), (void, 4u32)].to_xdr(&e)
        );
        assert_eq!(expected.3.to_xdr(&e), vec![&e, raw].to_xdr(&e));
        assert_eq!(expected.4, 2);
        assert_eq!(actual.to_xdr(&e), expected.to_xdr(&e));
    }
}

#[test]
fn a_contracttype_field_serializes_before_entering_a_collection() {
    // The native testutils macro adds a ScVal conversion for Option<Val>
    // that the Wasm guest does not require. Check the exact SDK tuple
    // layout directly on Wasm, before applying any typed decoder.
    let source = r#"#![no_std]
        use soroban_sdk::{contract, contractimpl, contracttype, vec, Env, Val};
        #[contracttype] pub struct Marker(pub Option<Val>);
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn encode(e: Env, raw: Val) -> Val {
                let rows = vec![&e, Marker(Some(raw))];
                rows.to_val()
            }
        }"#;
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let contract = e.register(module.wasm.as_slice(), ());
    for raw in [Val::from_void().to_val(), Val::from_u32(12).to_val()] {
        let val: Val =
            e.invoke_contract(&contract, &Symbol::new(&e, "encode"), (raw,).into_val(&e));
        assert_eq!(val.to_xdr(&e), vec![&e, vec![&e, raw]].to_xdr(&e));
    }
}

#[test]
fn map_macro_evaluates_all_inputs_before_allocating_a_map() {
    // The pinned host assigns consecutive even relative handles to
    // returned objects. Neither map_new nor map_put may slip between
    // the three bytes_new calls. Only the delta is observable here.
    let source = r#"#![no_std]
        use soroban_sdk::{contract, contractimpl, map, Bytes, Env};
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn order(e: Env) -> (u64, u64) {
                let before = Bytes::new(&e).to_val().get_payload();
                let m = map![&e,
                    (0u32, Bytes::new(&e).to_val().get_payload()),
                    (1u32, Bytes::new(&e).to_val().get_payload())
                ];
                (m.get_unchecked(0) - before, m.get_unchecked(1) - before)
            }
        }"#;
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let contract = e.register(module.wasm.as_slice(), ());
    let observed: (u64, u64) = e.invoke_contract(&contract, &Symbol::new(&e, "order"), vec![&e]);
    assert_eq!(observed, (2u64 << 32, 4u64 << 32));
}

#[path = "wire/sparse.rs"]
mod sparse;

fn check_sparse_guest(optional: bool) {
    use sparse::{Sparse, SparseClient};
    let source = concat!("#![no_std]\n", include_str!("wire/sparse.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Sparse, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = SparseClient::new(&e, &sdk_id);
    let wasm = SparseClient::new(&e, &wasm_id);
    for (raw, void, error) in [
        (Val::from_void().to_val(), true, false),
        (Error::from_contract_error(7).to_val(), false, true),
        (Val::from_u32(9).to_val(), false, false),
        (Bytes::from_slice(&e, b"live").to_val(), false, false),
    ] {
        let (expected, actual, flag) = if optional {
            (sdk.optional(&raw), wasm.optional(&raw), void)
        } else {
            (sdk.reply(&raw), wasm.reply(&raw), error)
        };
        assert_eq!(expected.0.to_xdr(&e), vec![&e, raw].to_xdr(&e));
        assert_eq!(expected.1, flag);
        assert_eq!(actual.to_xdr(&e), expected.to_xdr(&e));
    }
}

#[test]
fn sparse_option_of_result_forwards_void_before_decoding_the_result() {
    check_sparse_guest(true);
}

#[test]
fn sparse_result_of_option_forwards_error_before_decoding_the_option() {
    check_sparse_guest(false);
}

#[test]
fn sparse_updates_match_the_sdk_and_defer_declared_error_checks_until_read() {
    use sparse::{Sparse, SparseClient};
    let source = concat!("#![no_std]\n", include_str!("wire/sparse.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Sparse, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = SparseClient::new(&e, &sdk_id);
    let wasm = SparseClient::new(&e, &wasm_id);
    for (raw, rejected) in [
        (Val::from_void().to_val(), 0u32),
        (Error::from_contract_error(7).to_val(), 0),
        (Error::from_contract_error(91).to_val(), 91),
        (Val::from_u32(8).to_val(), 0),
        (Bytes::from_slice(&e, b"payload").to_val(), 0),
    ] {
        let expected = sdk.edits(&raw);
        let actual = wasm.edits(&raw);
        assert_eq!(expected.0.to_xdr(&e), vec![&e, raw, raw, raw].to_xdr(&e));
        assert_eq!(expected.1.to_xdr(&e), map![&e, (raw, raw)].to_xdr(&e));
        assert_eq!(
            expected.2.to_xdr(&e),
            soroban_sdk::Map::<Val, Val>::new(&e).to_xdr(&e)
        );
        assert!(expected.3 && expected.6 && expected.7);
        assert_eq!(expected.4, raw.is_void());
        assert_eq!(expected.5, raw.get_payload() & 255 == 3);
        assert_eq!(actual.to_xdr(&e), expected.to_xdr(&e));

        // The unknown contract code is a valid encoded item. Both
        // try_get calls return it unchanged as a conversion failure.
        let expected = sdk.lazy(&raw);
        let actual = wasm.lazy(&raw);
        assert_eq!(expected.0.to_xdr(&e), vec![&e, raw].to_xdr(&e));
        assert_eq!(expected.1.to_xdr(&e), map![&e, (1u32, raw)].to_xdr(&e));
        assert_eq!((expected.2, expected.3), (rejected, rejected));
        assert_eq!(actual.to_xdr(&e), expected.to_xdr(&e));
    }
}

#[test]
fn sparse_public_collections_preserve_the_original_inputs_and_typed_outputs() {
    use sparse::{Sparse, SparseClient};
    let source = concat!("#![no_std]\n", include_str!("wire/sparse.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Sparse, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = SparseClient::new(&e, &sdk_id);
    let wasm = SparseClient::new(&e, &wasm_id);
    let queue = soroban_sdk::Vec::new(&e);
    let rates = soroban_sdk::Map::new(&e);
    for raw in [
        Val::from_void().to_val(),
        Error::from_contract_error(7).to_val(),
        Bytes::new(&e).to_val(),
    ] {
        let expected = sdk.push(&queue, &raw);
        let actual = wasm.push(&queue, &raw);
        assert_eq!(actual.get_unchecked(0).is_none(), raw.is_void());
        assert_eq!(actual.to_xdr(&e), expected.to_xdr(&e));
        let expected = sdk.put(&rates, &raw);
        let actual = wasm.put(&rates, &raw);
        assert_eq!(
            actual.get_unchecked(1).is_err(),
            raw.get_payload() & 255 == 3
        );
        assert_eq!(actual.to_xdr(&e), expected.to_xdr(&e));
        assert!(queue.is_empty() && rates.is_empty());
    }
}

#[path = "wire/recovery.rs"]
mod recovery;

#[test]
fn sdk_conversion_errors_are_recoverable_locally_and_rollback_at_the_host_boundary() {
    use recovery::{Recovery, RecoveryClient};
    use soroban_sdk::{
        xdr::{ScErrorCode, ScErrorType},
        FromVal, Map, Vec,
    };

    let source = concat!("#![no_std]\n", include_str!("wire/recovery.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Recovery, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = RecoveryClient::new(&e, &sdk_id);
    let wasm = RecoveryClient::new(&e, &wasm_id);

    let good = vec![&e, 7u32];
    assert_eq!(sdk.remember(&good, &1), 7);
    assert_eq!(wasm.remember(&good, &1), 7);

    // A malformed key and a malformed value both normalize in MapTryIter.
    let bad_key = map![&e, (false, 7u64)].to_val();
    let bad_value = map![&e, (1u32, false)].to_val();
    for raw in [
        Val::TRUE.to_val(),
        Error::from_contract_error(91).to_val(),
        Bytes::new(&e).to_val(),
    ] {
        for wrong in [bad_key, bad_value] {
            let prices = Map::<u32, u64>::from_val(&e, &wrong);
            let expected = sdk.inspect(&raw, &prices);
            assert_eq!(expected, (true, true, true, true, 2, 13));
            assert_eq!(wasm.inspect(&raw, &prices), expected);
        }

        // Inside the function ? promotes the marker to Value/UnexpectedType.
        // On frame exit, the host rejects a non-contract Error as
        // Context/InvalidAction and rolls back the preceding write.
        let row = vec![&e, raw];
        for id in [&sdk_id, &wasm_id] {
            let response = e.try_invoke_contract::<u32, Error>(
                id,
                &Symbol::new(&e, "remember"),
                (row.clone(), 2u32).into_val(&e),
            );
            assert_eq!(
                response.unwrap_err().unwrap(),
                Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction)
            );
        }
        assert_eq!(sdk.saved(), 1);
        assert_eq!(wasm.saved(), 1);
    }
    // A missing item is Ok(None), so this frame commits.
    let empty = Vec::<u32>::new(&e);
    assert_eq!(sdk.remember(&empty, &3), 17);
    assert_eq!(wasm.remember(&empty, &3), 17);
    assert_eq!(sdk.saved(), 3);
    assert_eq!(wasm.saved(), 3);
}

#[path = "wire/returns.rs"]
mod returns;

#[test]
fn sparse_private_values_getters_and_public_returns_follow_sdk_boundaries() {
    use returns::{Returns, ReturnsClient};
    let source = concat!("#![no_std]\n", include_str!("wire/returns.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Returns, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = ReturnsClient::new(&e, &sdk_id);
    let wasm = ReturnsClient::new(&e, &wasm_id);
    let mut committed = 0u32;
    let mut mark = 0u32;
    for (raw, failure) in [
        (Val::from_void().to_val(), None),
        (Val::from_u32(0).to_val(), None),
        (Error::from_contract_error(7).to_val(), Some(7u32)),
        (Error::from_contract_error(91).to_val(), Some(91)),
        (Bytes::from_slice(&e, b"nested").to_val(), None),
    ] {
        let void = raw.is_void();
        let err = failure.is_some();
        let oracle = (true, true, void, err, err, void, true, true);
        assert_eq!(sdk.observe(&raw), oracle);
        assert_eq!(wasm.observe(&raw), oracle);

        // Read the unconverted invocation outcome. In particular code 91
        // must reach the host unchanged rather than triggering an eager
        // Refusal downcast. Both error codes must roll back the write.
        for name in ["optional", "reply"] {
            for early in [false, true] {
                mark += 1;
                for id in [&sdk_id, &wasm_id] {
                    let result = e.try_invoke_contract::<Val, Error>(
                        id,
                        &Symbol::new(&e, name),
                        (raw, early, mark).into_val(&e),
                    );
                    match failure {
                        Some(code) => assert_eq!(
                            result.unwrap_err().unwrap(),
                            Error::from_contract_error(code)
                        ),
                        None => assert_eq!(result.unwrap().unwrap().to_xdr(&e), raw.to_xdr(&e)),
                    }
                }
                if failure.is_none() {
                    committed = mark;
                }
                assert_eq!(sdk.saved(), committed);
                assert_eq!(wasm.saved(), committed);
            }
        }
    }
}

#[test]
fn sparse_direct_calls_keep_rust_variants_and_intermediate_writes() {
    use returns::{Returns, ReturnsClient};
    let source = concat!("#![no_std]\n", include_str!("wire/returns.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Returns, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = ReturnsClient::new(&e, &sdk_id);
    let wasm = ReturnsClient::new(&e, &wasm_id);
    // A direct Rust call is not a host invocation. It can observe
    // Some(Ok(Void)) and Ok(Some(Error)), then commit both writes.
    for raw in [
        Val::from_void().to_val(),
        Error::from_contract_error(7).to_val(),
        Error::from_contract_error(91).to_val(),
        Bytes::new(&e).to_val(),
    ] {
        for early in [false, true] {
            let expected = sdk.direct(&raw, &early);
            assert_eq!(expected, (true, true, 31, 47));
            assert_eq!(wasm.direct(&raw, &early), expected);
            assert_eq!(sdk.saved(), 47);
            assert_eq!(wasm.saved(), 47);
        }
    }
}

#[test]
fn sparse_direct_calls_retain_simple_val_inputs_and_return_tags() {
    use returns::{Returns, ReturnsClient};
    let source = concat!("#![no_std]\n", include_str!("wire/returns.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Returns, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = ReturnsClient::new(&e, &sdk_id);
    let wasm = ReturnsClient::new(&e, &wasm_id);
    for raw in [
        Val::from_void().to_val(),
        Error::from_contract_error(7).to_val(),
        Error::from_contract_error(91).to_val(),
        Bytes::new(&e).to_val(),
    ] {
        let expected = sdk.ordinary(&raw);
        assert_eq!(expected, (true, true, true, true));
        assert_eq!(wasm.ordinary(&raw), expected);
    }

    // The external wrapper still checks its inputs. The same reserved
    // words become None and Err once the generated client sends them.
    let item = Some(Val::from_void().to_val());
    let reply = Ok(Error::from_contract_error(7).to_val());
    assert_eq!(sdk.classify(&item, &reply), (false, false));
    assert_eq!(wasm.classify(&item, &reply), (false, false));
}

#[test]
fn sparse_direct_calls_preserve_tuple_inputs_and_outputs() {
    use returns::{Returns, ReturnsClient};
    let source = concat!("#![no_std]\n", include_str!("wire/returns.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Returns, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = ReturnsClient::new(&e, &sdk_id);
    let wasm = ReturnsClient::new(&e, &wasm_id);
    for raw in [
        Val::from_void().to_val(),
        Error::from_contract_error(7).to_val(),
        Bytes::new(&e).to_val(),
    ] {
        let expected = sdk.product(&raw);
        assert_eq!(expected, (true, true, true, true));
        assert_eq!(wasm.product(&raw), expected);
        let encoded = sdk.packed(&raw);
        assert_eq!(encoded.0.is_none(), raw.is_void());
        assert_eq!(encoded.1.is_err(), raw.get_payload() & 255 == 3);
        assert_eq!(wasm.packed(&raw).to_xdr(&e), encoded.to_xdr(&e));
        assert_eq!(sdk.consume(&encoded), wasm.consume(&encoded));
    }
}

#[test]
fn sparse_direct_function_items_observe_typed_sdk_reads_and_local_arguments() {
    use returns::{Returns, ReturnsClient};
    let source = concat!("#![no_std]\n", include_str!("wire/returns.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Returns, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = ReturnsClient::new(&e, &sdk_id);
    let wasm = ReturnsClient::new(&e, &wasm_id);
    for raw in [
        Val::from_void().to_val(),
        Val::from_u32(0).to_val(),
        Error::from_contract_error(91).to_val(),
        Bytes::new(&e).to_val(),
    ] {
        // Vec::get decodes a hit before calling seen. Its argument
        // matches the generated client's wire conversion. A local
        // array map calls the Rust method with the original Some.
        let observed = sdk.callback(&raw);
        assert_eq!(observed, (!raw.is_void(), false, true));
        assert_eq!(wasm.callback(&raw), observed);
        assert_eq!(sdk.seen(&Some(raw)), observed.0);
        assert_eq!(wasm.seen(&Some(raw)), observed.0);
    }
}

#[test]
fn sparse_direct_calls_keep_tagged_fields_inside_nested_contract_records() {
    // SDK testutils adds a ScVal conversion for Option<Val> records
    // that a Wasm guest does not need. Inspect both boundaries directly.
    let source = r#"#![no_std]
        use soroban_sdk::{contract, contractimpl, contracttype, Error, Val};
        #[contracttype] pub struct Packet { pub item: Option<Val>, pub reply: Result<Val, Error> }
        #[contracttype] pub struct Envelope { pub inner: Packet }
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn packed(raw: Val) -> Envelope {
                Envelope { inner: Packet { item: Some(raw), reply: Ok(raw) } }
            }
            pub fn consume(value: Envelope) -> (bool, bool) {
                (value.inner.item.is_some(), value.inner.reply.is_ok())
            }
            pub fn direct(raw: Val) -> (bool, bool) {
                Self::consume(Self::packed(raw))
            }
        }"#;
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let id = e.register(module.wasm.as_slice(), ());
    for raw in [
        Val::from_void().to_val(),
        Error::from_contract_error(7).to_val(),
    ] {
        let invoke = |name: &str, arg: Val| {
            e.invoke_contract::<(bool, bool)>(&id, &Symbol::new(&e, name), (arg,).into_val(&e))
        };
        assert_eq!(invoke("direct", raw), (true, true));
        let value = e.invoke_contract::<Val>(&id, &Symbol::new(&e, "packed"), (raw,).into_val(&e));
        assert_eq!(
            invoke("consume", value),
            (!raw.is_void(), raw.get_payload() & 255 != 3)
        );
    }
}

#[path = "wire/inputs.rs"]
mod inputs;

#[test]
fn typed_arrays_and_slice_prefixes_encode_each_live_val_once() {
    use inputs::{Inputs, InputsClient};
    let source = concat!("#![no_std]\n", include_str!("wire/inputs.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk_id = e.register(Inputs, ());
    let wasm_id = e.register(module.wasm.as_slice(), ());
    let sdk = InputsClient::new(&e, &sdk_id);
    let wasm = InputsClient::new(&e, &wasm_id);
    for raw in [
        Val::from_void().to_val(),
        Error::from_contract_error(91).to_val(),
        Val::from_u32(8).to_val(),
        Bytes::from_slice(&e, b"payload").to_val(),
    ] {
        let pair = vec![&e, raw, raw].to_val();
        let empty = Val::from_void().to_val();
        for n in 0..=2 {
            let expected = sdk.encode(&raw, &n);
            let actual = wasm.encode(&raw, &n);
            let data = match n {
                0 => soroban_sdk::Vec::<Val>::new(&e),
                1 => vec![&e, raw, raw],
                _ => vec![&e, raw, empty, raw, empty],
            };
            let tail: Val = (map![&e, (7u32, raw)], data).into_val(&e);
            let oracle = (pair, pair, pair, tail, 1111u32).to_xdr(&e);
            assert_eq!(expected.to_xdr(&e), oracle);
            assert_eq!(actual.to_xdr(&e), oracle);
        }
    }
}

#[path = "wire/byte_words.rs"]
mod byte_words;

#[test]
fn sdk_byte_arrays_in_collections_decode_on_access_and_keep_failed_pops() {
    use byte_words::{ByteWords, ByteWordsClient};
    use soroban_sdk::{xdr::ScErrorCode, Map, Vec};
    let source = concat!("#![no_std]\n", include_str!("wire/byte_words.rs"));
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let a = e.register(ByteWords, ());
    let b = e.register(module.wasm.as_slice(), ());
    let sdk = ByteWordsClient::new(&e, &a);
    let wasm = ByteWordsClient::new(&e, &b);
    for n in [0u32, 7, 0x8000_00ff, u32::MAX] {
        let expected = (n, n.wrapping_add(1), 2, 1);
        assert_eq!(sdk.make(&n), expected);
        assert_eq!(wasm.make(&n), expected);
        let wire = vec![
            &e,
            Bytes::from_array(&e, &n.to_be_bytes()),
            Bytes::from_array(&e, &[0; 4]),
        ]
        .to_xdr(&e);
        assert_eq!(sdk.export(&n).to_xdr(&e), wire);
        assert_eq!(wasm.export(&n).to_xdr(&e), wire);
    }
    let good = 0x8922_00fe_u32;
    let item = Bytes::from_array(&e, &good.to_be_bytes()).to_val();
    let size = ScErrorCode::UnexpectedSize as u32;
    let tag = ScErrorCode::UnexpectedType as u32;
    let empty = Vec::<Val>::new(&e).to_val();
    for client in [&sdk, &wasm] {
        assert_eq!(client.take(&empty), (0, 0, 0));
        assert_eq!(client.nested(&empty), (0, 0));
        assert_eq!(client.row(&empty), (0, 0, 0));
        let short = Bytes::from_array(&e, &[1, 2, 3]).to_val();
        let wrong = Val::from_u32(7).to_val();
        let none = Val::VOID.to_val();
        let full = (item, (item, good)).to_xdr(&e);
        assert_eq!(client.rows(&good).to_xdr(&e), full);
        for (a, b, last, expected) in [
            (item, item, wrong, (7, good, 0)),
            (item, none, wrong, (good ^ 7, good, 0)),
            (item, short, none, (size, size, 1)),
            (short, wrong, wrong, (size, size, 1)),
            (wrong, short, wrong, (tag, tag, 1)),
            (item, none, none, (tag, tag, 1)),
            (item, wrong, wrong, (tag, tag, 1)),
        ] {
            let row: Val = (a, (b, last)).into_val(&e);
            let data = vec![&e, row].to_val();
            assert_eq!(client.row(&data), expected);
        }
        let not_tuple = vec![&e, wrong].to_val();
        assert_eq!(client.row(&not_tuple), (tag, tag, 1));
        let truncated: Val = (item,).into_val(&e);
        assert!(client.try_row(&vec![&e, truncated].to_val()).is_err());
        assert_eq!(client.visit(&empty), 0);
    }
    for (head, expected) in [
        (item, good),
        (Bytes::from_array(&e, &[0; 3]).to_val(), size),
        (Bytes::from_array(&e, &[0; 5]).to_val(), size),
        (Val::from_u32(23).to_val(), tag),
        (Val::from_void().to_val(), tag),
    ] {
        let raw = vec![&e, head, Val::from_u32(8).to_val()].to_val();
        let key = 1000u32;
        let mut pairs = Map::<Bytes, Val>::new(&e);
        pairs.set(Bytes::from_array(&e, &key.to_be_bytes()), head);
        let map = pairs.to_val();
        for client in [&sdk, &wasm] {
            let left = if expected == good { 1 } else { 2 };
            assert_eq!(client.take(&raw), (expected, expected, left));
            assert_eq!(client.visit(&raw), expected);
            assert_eq!(client.lookup(&map, &key), expected);
            assert_eq!(client.lookup(&map, &0), 0);
            let opt = if head.is_void() {
                (1, 1)
            } else {
                (expected, left)
            };
            assert_eq!(client.nested(&raw), opt);
            if expected == good {
                assert_eq!(client.first(&raw), good);
            } else {
                assert!(client.try_first(&raw).is_err());
            }
        }
    }
}

fn independent_guests(
    source: &str,
    reference_path: &str,
) -> impl Iterator<Item = (&'static str, std::vec::Vec<u8>)> {
    let guest = compile_unverified(source).unwrap();
    let reference = std::env::var_os(reference_path).map(|p| std::fs::read(p).unwrap());
    std::iter::once(("Rattle", guest.wasm)).chain(reference.map(|wasm| ("rustc", wasm)))
}

#[test]
fn eager_defaults_allocate_after_the_selected_storage_handle() {
    // Native contracts receive absolute object handles. Compare only
    // guest-local deltas on Wasm. A hit returns the first fresh handle,
    // then allocates the unused default. A miss returns the default.
    use soroban_env_host::Tag;
    for (compiler, bytes) in independent_guests(
        include_str!("wire/storage_order.rs"),
        "RATTLE_STORAGE_ORDER_WASM",
    ) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let id = e.register(bytes.as_slice(), ());
        e.as_contract(&id, || {
            e.storage()
                .persistent()
                .set(&1u32, &Bytes::from_slice(&e, b"hit"));
            e.storage().instance().set(&1u32, &vec![&e, 5u32]);
            e.storage().temporary().set(&1u32, &map![&e, (1u32, 7u32)]);
            e.storage().persistent().set(&2u32, &false);
            e.storage().instance().set(&2u32, &false);
            e.storage().temporary().set(&2u32, &false);
        });
        // get_payload retains the tag in the low byte. Only the high
        // word is the object handle. Check both, including cross-type
        // differences relative to the initial Bytes allocation.
        for (method, tag) in [
            ("bytes", Tag::BytesObject),
            ("data", Tag::BytesObject),
            ("vector", Tag::VecObject),
            ("map", Tag::MapObject),
        ] {
            let selected = (2u64 << 32) + (tag as u64 - Tag::BytesObject as u64);
            let name = Symbol::new(&e, method);
            let order = |key: u32| e.invoke_contract::<(u64, u64)>(&id, &name, (key,).into_val(&e));
            assert_eq!(order(0), (selected, 4 << 32), "{compiler} missing {method}");
            assert_eq!(order(1), (selected, 6 << 32), "{compiler} present {method}");
            assert!(e
                .try_invoke_contract::<Val, Error>(&id, &name, (2u32,).into_val(&e))
                .is_err());
        }
    }
}
