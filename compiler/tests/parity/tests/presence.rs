//! A present Void, a missing key and an invalid value have independent outcomes.
use super::Pair;
use soroban_sdk::{map, vec, Error, IntoVal, Map, Val, Vec};

#[test]
fn void_items_are_present_and_can_be_removed() {
    let p = Pair::new("presence");
    let e = p.env();
    let items: Vec<Val> = vec![e, ().into_val(e), 9u32.into_val(e), ().into_val(e)];
    p.returns("inspect", (&items, 0u32), (true, true, true));
    p.returns("inspect", (&items, 1u32), (true, true, false));
    p.returns("inspect", (&items, 3u32), (false, false, false));
    p.returns("inspect", (&items, u32::MAX), (false, false, false));
    p.returns("withdraw", (&items,), (true, true, 1u32));
    p.returns("withdraw", (vec![e, ()],), (true, false, 0u32));
    p.returns("withdraw", (Vec::<Val>::new(e),), (false, false, 0u32));
}

#[test]
fn a_present_none_is_distinct_from_absence_and_invalid_data() {
    let p = Pair::new("presence");
    let e = p.env();
    let prices: Map<u32, Val> = map![
        e,
        (1u32, ().into_val(e)),
        (2u32, 9u32.into_val(e)),
        (3u32, true.into_val(e))
    ];
    for (key, state, value) in [(0u32, 0u32, 0u32), (1, 1, 0), (2, 2, 9), (3, 3, 0)] {
        p.returns("lookup", (&prices, key), (state, value));
    }
}

#[test]
fn failed_unit_conversion_never_consumes_the_element() {
    let p = Pair::new("presence");
    let e = p.env();
    p.returns("marker", (Vec::<()>::new(e),), (0u32, 0u32));
    p.returns("marker", (vec![e, (), ()],), (1u32, 1u32));
    p.returns("marker", (vec![e, true],), (2u32, 1u32));
}

#[test]
fn ledger_void_survives_a_read_then_disappears_after_removal() {
    let p = Pair::new("presence");
    for save in [false, true, false] {
        p.returns("ledger", (save,), (save, save));
    }
}

#[test]
fn a_public_option_serializes_the_supplied_word_even_when_it_is_void() {
    let p = Pair::new("presence");
    p.returns("optional", ((),), ());
    p.returns("optional", (false,), false);
    p.returns("optional", (0u32,), 0u32);
}

#[test]
fn the_host_preserves_the_error_code_of_a_returned_error_word() {
    let p = Pair::new("presence");
    for code in [0u32, 9, u32::MAX] {
        p.returns("outcome", (code, false), code);
        assert_eq!(
            p.compare("outcome", (code, true)),
            Err(Error::from_contract_error(code))
        );
    }
}

#[test]
fn local_results_preserve_the_variant_even_for_identical_payloads() {
    let p = Pair::new("presence");
    let error = Error::from_contract_error(7).to_val();
    p.returns("local", (error, false), (true, true));
    p.returns("local", (error, true), (false, false));
    p.returns("local", ((), false), (true, true));
    p.returns("local", (7u32, false), (true, true));
}

#[test]
fn a_struct_keeps_its_option_until_the_sdk_encodes_it_for_storage() {
    let p = Pair::new("presence");
    for (v, owner, void) in [
        (Val::VOID.to_val(), 1u32, true),
        (Val::from_u32(0).to_val(), 7, false),
        (false.into_val(p.env()), u32::MAX, false),
    ] {
        p.returns("snapshot", (v, owner), (true, void, void, owner));
    }
}

#[test]
fn tuple_and_variant_tags_survive_until_the_wire_round_trip() {
    let p = Pair::new("presence");
    for (v, present) in [
        (Val::VOID.to_val(), false),
        (Val::from_u32(0).to_val(), true),
        (Error::from_contract_error(7).to_val(), true),
    ] {
        for error in [false, true] {
            p.returns("carried", (v, error, true), (true, true, present, !error));
            p.returns("carried", (v, error, false), (false, false, false, false));
        }
    }
}

#[test]
fn a_private_record_return_never_crosses_the_wire() {
    let p = Pair::new("presence");
    for (v, w) in [
        (Val::VOID.to_val(), Error::from_contract_error(7).to_val()),
        (Val::from_u32(0).to_val(), false.into_val(p.env())),
    ] {
        p.returns("handoff", (v, w), (true, true));
    }
}

#[test]
fn a_missing_entry_uses_the_local_record_without_reencoding_it() {
    let p = Pair::new("presence");
    for save in [false, true, false] {
        for empty in [true, false] {
            let absent = !save && empty;
            p.returns("fallback", (save, empty), (absent, absent));
        }
    }
}

#[test]
fn update_returns_the_original_record_before_its_storage_encoding() {
    let p = Pair::new("presence");
    for _ in 0..2 {
        p.returns("refresh", (), (true, true, true, true));
    }
}

#[test]
fn a_saved_record_still_checks_the_exact_error_category_and_code() {
    use soroban_sdk::xdr::{ScErrorCode, ScErrorType};
    let p = Pair::new("presence");
    let wrong_type = Error::from_type_and_code(ScErrorType::Value, ScErrorCode::MissingValue);
    for (word, accepted) in [
        (Val::VOID.to_val(), true),
        (Val::from_u32(3).to_val(), true),
        (Error::from_contract_error(3).to_val(), true),
        (Error::from_contract_error(99).to_val(), false),
        (Error::from_contract_error(u32::MAX).to_val(), false),
        (wrong_type.to_val(), false),
    ] {
        p.returns("accept", (word,), accepted);
    }
}

#[test]
fn forwarding_an_object_key_preserves_ledger_identity() {
    use soroban_sdk::Bytes;
    let p = Pair::new("presence");
    let key = Bytes::from_slice(p.env(), b"invoice");
    p.returns("forward", (3u32, 91u32), true);
    p.returns("forward", (&key, u32::MAX), true);
    p.returns("forward", (&key, 0u32), true);
}

#[test]
fn a_submitted_quote_distinguishes_void_from_a_declared_and_an_unknown_error() {
    use soroban_sdk::xdr::{ScErrorCode, ScErrorType};
    let p = Pair::new("presence");
    let void = Val::VOID.to_val();
    let word = Val::from_u32(3).to_val();
    let known = Error::from_contract_error(3).to_val();
    let other = Error::from_contract_error(u32::MAX).to_val();
    let value = Error::from_type_and_code(ScErrorType::Value, ScErrorCode::MissingValue).to_val();
    p.returns("quote", (void, false), (false, 2u32, 3u32));
    p.returns("quote", (void, true), (true, 0u32, 0u32));
    p.returns("quote", (word, true), (true, 1u32, 0u32));
    p.returns("quote", (known, true), (true, 2u32, 3u32));
    p.returns("quote", (other, true), (true, 3u32, u32::MAX));
    p.returns(
        "quote",
        (value, true),
        (true, 3u32, ScErrorCode::MissingValue as u32),
    );
}
