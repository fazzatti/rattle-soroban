//! Isolated host probes for older SDK callers. These fixtures intentionally
//! let the test choose code hashes and are unsuitable as public factories.
use super::{artifacts, Pair};
use soroban_sdk::{
    symbol_short,
    testutils::{Address as _, Ledger},
    vec, Address, Bytes, BytesN, IntoVal, Val, Vec,
};

#[test]
fn former_storage_name_still_refers_to_persistent_state() {
    let p = Pair::new("compat");
    p.returns("has_entry", (39u32,), false);
    p.returns("verify_read", (39u32, 7u32), true);
    p.returns("has_entry", (39u32,), true);
    p.returns("has_entry", (38u32,), false);
}

#[test]
fn former_short_constructor_checks_the_actual_bytes_and_the_nine_byte_limit() {
    let p = Pair::new("compat");
    let text = "A_0zBC789D";
    for n in 0..=9u32 {
        p.returns(
            "short_prefix",
            (n,),
            soroban_sdk::Symbol::new(p.env(), &text[..n as usize]),
        );
    }
    for n in [10, 11, u32::MAX] {
        p.rejects("short_prefix", (n,));
    }
    for word in ["A_09", "abcd", "____", "99ZZ"] {
        let n = u32::from_be_bytes(word.as_bytes().try_into().unwrap());
        p.returns("short_code", (n,), soroban_sdk::Symbol::new(p.env(), word));
    }
    for bytes in [*b"A-09", *b"***!", *b"\xc3\xa9AB", [0; 4], [0xff; 4]] {
        p.rejects("short_code", (u32::from_be_bytes(bytes),));
    }
}

#[test]
fn earlier_type_aliases_round_trip_the_corresponding_sdk_values() {
    use soroban_sdk::{
        crypto::{bls12_381::Bls12381Fr, bn254::Bn254Fr},
        U256,
    };
    let p = Pair::new("compat");
    let e = p.env();
    let a = BytesN::from_array(e, &[1; 48]);
    let b = BytesN::from_array(e, &[2; 96]);
    let c = BytesN::from_array(e, &[3; 192]);
    let bad = BytesN::from_array(e, &[0xa1; 48]);
    let wrong = BytesN::from_array(e, &[0xaa; 96]);
    let other = BytesN::from_array(e, &[0xc4; 192]);
    let zero = U256::from_u32(e, 0);
    p.rejects("old_shapes", (&bad, &wrong, &other, &zero));
    p.rejects("old_shapes", (&bad, &b, &c, &zero));
    p.rejects("old_shapes", (&a, &wrong, &c, &zero));
    for n in [U256::from_u32(e, 37), U256::max_value(e)] {
        let first = Bls12381Fr::from_u256(n.clone()).to_u256();
        let second = Bn254Fr::from_u256(n.clone()).to_u256();
        p.returns(
            "old_shapes",
            (&a, &b, &c, n),
            (&a, &b, &b, &c, first, second),
        );
    }
}

#[test]
fn infallible_views_check_only_the_requested_word_and_keep_message_effects() {
    let p = Pair::new("compat");
    let e = p.env();
    let raw: Vec<Val> = vec![e, true.into_val(e), 7u32.into_val(e), u32::MAX.into_val(e)];
    p.returns("view", (&raw, 1u32), (7u32, 8u32, 2u32));
    for i in [0u32, 2, 3, u32::MAX] {
        p.rejects("view", (&raw, i));
    }
    p.returns("view", (vec![e, 0u32], 0u32), (0u32, 1u32, 1u32));
}

#[test]
fn generic_storage_reads_distinguish_missing_and_replaced_values() {
    let p = Pair::new("compat");
    for k in [0u32, 39, u32::MAX] {
        for n in [u32::MAX, 7, 0] {
            p.returns("verify_read", (k, n), true);
        }
    }
}

#[test]
fn storage_reads_project_only_the_live_word_and_roll_back_bad_casts() {
    let p = Pair::new("compat");
    for key in [
        symbol_short!("Price"),
        soroban_sdk::Symbol::new(p.env(), "longer_label"),
    ] {
        for n in [0u32, 7, u32::MAX] {
            p.returns("read_word", (&key, n), n);
            p.returns("retype", (&key, n, false), n);
            p.rejects("retype", (&key, n, true));
            p.returns("present_word", (&key,), (true, true, true));
            p.returns("bump_word", (&key, n), n.wrapping_add(1));
        }
    }
}

#[test]
fn hidden_panic_alias_preserves_the_contract_error_code() {
    let p = Pair::new("compat");
    for id in [0u32, 29, u32::MAX] {
        p.returns("legacy", (id, true), id);
        assert_eq!(
            p.compare("legacy", (id, false)),
            Err(soroban_sdk::Error::from_contract_error(id))
        );
    }
}

#[test]
fn explicit_receivers_preserve_mutations_and_the_supplied_environment() {
    let p = Pair::new("compat");
    let sequence = p.env().ledger().sequence();
    for n in [0u32, 99, u32::MAX] {
        let saved = n.wrapping_add(1);
        p.returns("qualified", (n, ()), (saved, 2u32, true, sequence));
        p.returns("qualified", (n, n), (saved, 2u32, false, sequence));
    }
}

#[test]
fn hidden_aliases_evaluate_arguments_even_in_release_and_keep_contract_errors() {
    let p = Pair::new("compat");
    for id in [0u32, 29, u32::MAX] {
        p.returns(
            "labels",
            (id, true),
            (
                soroban_sdk::String::from_str(p.env(), "label"),
                id.wrapping_add(1),
            ),
        );
        assert_eq!(
            p.compare("labels", (id, false)),
            Err(soroban_sdk::Error::from_contract_error(id))
        );
    }
}

#[test]
fn logs_evaluate_arguments_and_topics_keep_the_original_value() {
    let p = Pair::new("compat");
    let version = p.env().ledger().get().protocol_version;
    for id in [0u32, 7, u32::MAX] {
        p.returns("audit", (id,), (version, id.wrapping_add(1)));
    }
}

#[test]
fn topic_vectors_can_be_empty_or_heterogeneous() {
    let p = Pair::new("compat");
    let e = p.env();
    let topics: Vec<Val> = vec![e, symbol_short!("batch").into_val(e), 9u32.into_val(e)];
    p.returns("replay", (topics, true), ());
    p.returns("replay", (Vec::<Val>::new(e), 11u32), ());
}

#[test]
fn old_prng_ranges_preserve_inclusive_endpoints_and_errors() {
    let p = Pair::new("compat");
    p.returns("draw", (u64::MAX, u64::MAX), u64::MAX);
    p.compare("draw", (1u64, 11u64)).unwrap();
    p.rejects("draw", (5u64, 3u64));
}

fn upload(p: &Pair) -> BytesN<32> {
    let wasm = std::fs::read(artifacts().join("rust/reference_arithmetic.wasm")).unwrap();
    let bytes = Bytes::from_slice(p.env(), &wasm);
    let hash = p.env().crypto().sha256(&bytes).to_bytes();
    p.returns("upload", (bytes,), hash.clone());
    hash
}

#[test]
fn both_old_deploy_calls_install_once_at_the_expected_address() {
    let p = Pair::new("compat");
    let hash = upload(&p);
    for (method, byte) in [("install", 1), ("install_v2", 2)] {
        let salt = BytesN::from_array(p.env(), &[byte; 32]);
        let target = p
            .env()
            .deployer()
            .with_address(p.rust.address.clone(), salt.clone())
            .deployed_address();
        p.rejects(method, (&salt, BytesN::from_array(p.env(), &[0; 32])));
        p.returns(method, (&salt, &hash), target.clone());
        assert!(target.exists());
        p.rejects(method, (&salt, &hash));
    }
}

#[test]
fn a_failed_upgrade_can_be_retried_with_uploaded_code() {
    let mut p = Pair::new("compat");
    p.rejects("replace", (BytesN::from_array(p.env(), &[0; 32]),));
    let hash = upload(&p);
    p.returns("replace", (&hash,), ());

    // Only the shared replacement needs both original code keys. Adding
    // the other program before the upgrade makes the Rust reference CPU
    // depend on the Rattle digest through the host's lookup order. Install
    // the companions after recording every call to the original guests.
    for (g, other) in [
        (&mut p.rust, "rattle/compat.wasm"),
        (&mut p.rattle, "rust/reference_compat.wasm"),
    ] {
        let alternate = Address::generate(&g.env);
        g.register(
            &alternate,
            &std::fs::read(artifacts().join(other)).unwrap(),
            (),
        );
    }
    assert_eq!(p.rust.programs[0].1, p.rattle.programs[1].1);
    assert_eq!(p.rattle.programs[0].1, p.rust.programs[1].1);
    p.replacement_returns(&hash, "remainder", (-7i64, 3i64), -1i64);
    assert_eq!(
        p.rust.env.cost_estimate().resources().instructions,
        p.rattle.env.cost_estimate().resources().instructions
    );
}
