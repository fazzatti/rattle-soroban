use crate::Pair;
use soroban_sdk::{
    map, symbol_short, vec, xdr::ToXdr, Bytes, BytesN, IntoVal, Map, Symbol, TryFromVal, Val, Vec,
};

#[test]
fn contract_error_conversions_preserve_unknown_words_and_collapse_host_failures() {
    use soroban_sdk::{
        xdr::{ScErrorCode, ScErrorType},
        Error,
    };
    let p = Pair::new("extensions");
    for borrowed in [false, true] {
        let mut cases = std::collections::BTreeSet::new();
        for code in [0u32, 3, 4, u32::MAX] {
            let raw = Error::from_contract_error(code);
            p.returns("contract_error", (raw, borrowed), (code == 3, raw));
            p.returns("invocation_error", (raw, borrowed), (code == 3, Some(code)));
            cases.insert("Contract");
        }
        // MissingValue has the declared number but a different category.
        for (kind, code) in [
            (ScErrorType::Storage, ScErrorCode::MissingValue),
            (ScErrorType::Auth, ScErrorCode::InvalidAction),
        ] {
            let raw = Error::from_type_and_code(kind, code);
            p.returns("contract_error", (raw, borrowed), (false, raw));
            p.returns("invocation_error", (raw, borrowed), (false, None::<u32>));
            cases.insert("Abort");
        }
        super::variants::require("InvokeError", cases);
    }
}

#[test]
fn symbol_literals_use_guest_construction_while_raw_values_check_the_tag() {
    use soroban_sdk::xdr::{ScErrorCode, ScErrorType, ScVal};
    let p = Pair::new("extensions");
    let e = p.env();
    let void = Val::VOID.to_val();
    for (kind, text) in [
        (0u32, "approve"),
        (1, ""),
        (2, "Ab_cd9021"),
        (3, "transfer_1"),
        (4, "0123456789abcdef0123456789abcdef"),
    ] {
        let name = Symbol::new(e, text);
        p.returns("as_symbol", (kind, void), Some(name.clone()));
        p.returns("as_symbol", (8u32, name.clone()), Some(name));
    }
    for raw in [
        void,
        1u32.into_val(e),
        soroban_sdk::String::from_str(e, "approve").into_val(e),
    ] {
        p.returns("as_symbol", (8u32, raw), None::<Symbol>);
    }
    // The simulator exposes the symbol constructor's host error. SDK
    // try_call narrows every recoverable non-contract error to InvalidAction.
    for kind in 5u32..=7 {
        for guest in [&p.rust, &p.rattle] {
            let args = [ScVal::U32(kind), ScVal::Void];
            let tx = guest.simulate(&guest.address, "as_symbol", &args, None);
            assert_eq!(
                tx.result,
                Err((ScErrorType::Value, ScErrorCode::InvalidInput).into())
            );
        }
        assert_eq!(
            p.compare("as_symbol", (kind, void)),
            Err((ScErrorType::Context, ScErrorCode::InvalidAction).into())
        );
    }
}

#[test]
fn result_conversion_keeps_wrong_types_recoverable() {
    let p = Pair::new("extensions");
    for n in [0u32, 7, u32::MAX] {
        p.returns("convert", (n,), (Some(n), false, n));
        p.returns("require", (n,), (n, n, n, n));
        p.returns("nested", (n,), false);
    }
    let cases: [Val; 4] = [
        Val::VOID.into(),
        false.into_val(p.env()),
        1i32.into_val(p.env()),
        2u64.into_val(p.env()),
    ];
    for raw in cases {
        p.returns("convert", (raw,), (None::<u32>, true, 7u32));
        p.rejects("require", (raw,));
    }
    // Converting the vector only checks the handle. Reading an element
    // is the point where the SDK applies its declared item type.
    p.returns("nested", (vec![p.env(), false],), true);
}

#[test]
fn a_declared_error_is_data_while_an_unknown_error_rejects_the_conversion() {
    use soroban_sdk::{
        xdr::{ScErrorCode, ScErrorType},
        Error,
    };
    let p = Pair::new("extensions");
    let e = p.env();
    let known = Error::from_contract_error(3);
    let unknown = Error::from_contract_error(u32::MAX);
    let storage = Error::from_type_and_code(ScErrorType::Storage, ScErrorCode::MissingValue);
    let wrong = Error::from_type_and_code(ScErrorType::Value, ScErrorCode::UnexpectedType);
    for (raw, status, n, error) in [
        (3u32.into_val(e), 0u32, 3u32, None),
        (known.to_val(), 1, 3, None),
        (unknown.to_val(), 2, 0, Some(unknown)),
        (storage.to_val(), 2, 0, Some(storage)),
        (false.into_val(e), 2, 0, Some(wrong)),
        (Val::VOID.to_val(), 2, 0, Some(wrong)),
    ] {
        p.returns("quote", (raw,), (status, n, error));
        // A successfully decoded Err consumes one entry. A rejected
        // conversion leaves the front of the queue in place.
        let items: Vec<Val> = vec![e, raw, 9u32.into_val(e)];
        let left = if status == 2 { 2u32 } else { 1u32 };
        p.returns("queued", (items,), (status, n, error, left));
        // Map values are optional here. Void is a present None.
        let prices: Map<u32, Val> = map![e, (7u32, raw)];
        let expected = if raw.is_void() {
            (4, 0, None)
        } else {
            (status, n, error)
        };
        p.returns("listed", (prices, 7u32), expected);
    }
    p.returns(
        "queued",
        (Vec::<Val>::new(e),),
        (3u32, 0u32, None::<Error>, 0u32),
    );
    p.returns(
        "listed",
        (Map::<u32, Val>::new(e), 7u32),
        (3u32, 0u32, None::<Error>),
    );
}

#[test]
fn amounts_accept_small_and_object_words_of_the_same_width() {
    use soroban_sdk::{
        xdr::{ScErrorCode, ScErrorType},
        Error,
    };
    let p = Pair::new("extensions");
    let e = p.env();
    let wrong = Error::from_type_and_code(ScErrorType::Value, ScErrorCode::UnexpectedType);
    let amounts: [(Val, u32); 10] = [
        (0i64.into_val(e), 1),
        (i64::MIN.into_val(e), 1),
        (i64::MAX.into_val(e), 1),
        (0u64.into_val(e), 2),
        (u64::MAX.into_val(e), 2),
        (0i128.into_val(e), 3),
        (i128::MIN.into_val(e), 3),
        (i128::MAX.into_val(e), 3),
        (0u128.into_val(e), 4),
        (u128::MAX.into_val(e), 4),
    ];
    for (raw, kind) in amounts {
        p.returns("amount", (raw,), (kind, raw, None::<Error>));
    }
    for n in [i128::MIN, -1, 0, i128::MAX] {
        let items = vec![e, n, 40i128];
        p.returns("next_amount", (items,), (Some(n), None::<Error>, 1u32));
    }
    // Unlike Result conversion, a numeric conversion sees a contract
    // error as a mismatched tag. Nothing is removed on that path.
    let rejected: [Val; 4] = [
        Error::from_contract_error(3).to_val(),
        false.into_val(e),
        Val::VOID.to_val(),
        0u32.into_val(e),
    ];
    for raw in rejected {
        p.returns("amount", (raw,), (0u32, raw, Some(wrong)));
        let items: Vec<Val> = vec![e, raw, 40i128.into_val(e)];
        p.returns("next_amount", (items,), (None::<i128>, Some(wrong), 2u32));
    }
    p.returns(
        "next_amount",
        (Vec::<i128>::new(e),),
        (None::<i128>, None::<Error>, 0u32),
    );
}

#[test]
fn quote_rows_preserve_the_first_decoding_error_and_the_array_prefix() {
    use soroban_sdk::{
        xdr::{ScErrorCode, ScErrorType},
        Error,
    };
    let p = Pair::new("extensions");
    let e = p.env();
    for price in [0u32, 7, u32::MAX] {
        for live in [false, true] {
            p.returns("word_prefix", (price, live), (price, live, true));
        }
    }

    let wrong = Error::from_type_and_code(ScErrorType::Value, ScErrorCode::UnexpectedType);
    let known = Error::from_contract_error(3);
    let unknown = Error::from_contract_error(u32::MAX);
    let storage = Error::from_type_and_code(ScErrorType::Storage, ScErrorCode::MissingValue);
    let active = true.into_val(e);
    let missing = Val::VOID.to_val();
    let n = 37u32.into_val(e);
    for (price, live, expected) in [
        (n, active, (0u32, 37u32, None)),
        (n, false.into_val(e), (0, 0, None)),
        (known.to_val(), active, (1, 3, None)),
        (unknown.to_val(), active, (2, 0, Some(unknown))),
        (storage.to_val(), active, (2, 0, Some(storage))),
        (missing, active, (2, 0, Some(wrong))),
        (known.to_val(), missing, (2, 0, Some(wrong))),
        (unknown.to_val(), missing, (2, 0, Some(unknown))),
        (n, unknown.to_val(), (2, 0, Some(wrong))),
    ] {
        let row: Vec<Val> = vec![e, price, live];
        for via_xdr in [false, true] {
            p.returns("row", (&row, via_xdr), expected);
        }
        p.returns("word_row", (price, live, false), expected);
    }
    // An SDK Vec must match the complete wire arity before any decode.
    // An array checks the next index only after converting the previous one.
    for via_xdr in [false, true] {
        p.returns("row", (n, via_xdr), (2u32, 0u32, Some(wrong)));
        p.rejects("row", (vec![e, unknown.to_val()], via_xdr));
        p.rejects("row", (vec![e, n, active, n], via_xdr));
    }
    p.returns(
        "word_row",
        (unknown.to_val(), active, true),
        (2u32, 0u32, Some(unknown)),
    );
    p.rejects("word_row", (n, active, true));
}

#[test]
fn an_array_reply_distinguishes_width_and_tag_errors_from_an_aborted_call() {
    use soroban_sdk::xdr::ScErrorCode;
    let p = Pair::new("extensions");
    let e = p.env();
    let buffer = super::cross::target(&p, "buffer");
    let bytes = Bytes::from_slice(e, &[0x81, 0, 3, 0xf2, 5]);
    let cut = symbol_short!("cut");
    let width = (1u32, ScErrorCode::UnexpectedSize as u32);
    for (size, header) in [
        (0u32, width),
        (3, width),
        (4, (0, 0x8100_03f2)),
        (5, width),
        // A cut past the end aborts in the callee before conversion.
        (6, (3, 0)),
    ] {
        let args: Vec<Val> = (&bytes, size).into_val(e);
        let call = (&buffer, &cut, &args);
        p.returns("read_header", call, header);
        if size == 4 {
            p.returns("fetch_header", call, 0x8100_03f2u32);
        } else {
            p.rejects("fetch_header", call);
        }
        let price = if size > 5 { (4u32, 0u32) } else { (1, 0) };
        p.returns("read_price", call, price);
    }
    let number = super::cross::target(&p, "presence");
    let args: Vec<Val> = (9u32, false).into_val(e);
    let outcome = symbol_short!("outcome");
    let call = (&number, &outcome, &args);
    p.rejects("fetch_header", call);
    p.returns(
        "read_header",
        call,
        (1u32, ScErrorCode::UnexpectedType as u32),
    );
    p.returns("read_price", call, (0u32, 9u32));
}

#[test]
fn invoke_error_accepts_codes_outside_the_declared_price_error_enum() {
    let p = Pair::new("extensions");
    let e = p.env();
    let target = super::cross::target(&p, "presence");
    let outcome = symbol_short!("outcome");
    for code in [3u32, 99, u32::MAX] {
        let args: Vec<Val> = (code, true).into_val(e);
        let call = (&target, &outcome, &args);
        p.rejects("fetch_header", call);
        p.returns("read_header", call, (2u32, code));
        let channel = if code == 3 { 2u32 } else { 3u32 };
        p.returns("read_price", call, (channel, code));
    }
}

#[test]
fn valid_xdr_of_the_wrong_type_is_distinct_from_malformed_xdr() {
    let p = Pair::new("extensions");
    let e = p.env();
    for n in [0u32, 42, u32::MAX] {
        let bytes = n.to_xdr(e);
        p.returns("encode", (n,), (bytes.clone(), Some(n)));
        p.returns("decode", (bytes,), Some(n));
    }
    for bytes in [false.to_xdr(e), 1u64.to_xdr(e), (-1i32).to_xdr(e)] {
        p.returns("decode", (bytes,), None::<u32>);
    }
    p.rejects("decode", (Bytes::new(e),));
    p.rejects("decode", (Bytes::from_slice(e, &[0, 0, 0, 3, 1]),));
}

#[test]
fn unwrapping_the_iterator_is_lazy_and_traps_on_a_bad_item() {
    let p = Pair::new("extensions");
    let e = p.env();
    let bad: Vec<Val> = vec![e, 11u32.into_val(e), false.into_val(e)];
    p.returns("total", (bad.clone(), 0u32), 0u32);
    p.returns("total", (bad.clone(), 1u32), 11u32);
    p.rejects("total", (bad, 2u32));
    p.returns("total", (vec![e, 1u32, 2, 3, 4], u32::MAX), 10u32);
    p.rejects("total", (vec![e, 1u32, 2, 3, 4, 5], 0u32));
    p.rejects("total", (vec![e, u32::MAX, 1], 2u32));
}

#[test]
fn event_projections_agree_with_the_published_topics_and_payload() {
    let p = Pair::new("extensions");
    let e = p.env();
    for (route, station, final_stop) in [(0u32, 1u32, false), (777, u32::MAX, true)] {
        let data = map![
            e,
            (Symbol::new(e, "final_stop"), final_stop.into_val(e)),
            (symbol_short!("station"), station.into_val(e))
        ];
        let data: soroban_sdk::Map<Symbol, Val> = data;
        p.returns(
            "record",
            (route, station, final_stop),
            (
                (symbol_short!("parcel"), symbol_short!("scan"), route),
                data,
            ),
        );
        p.returns("parcel", (route, u64::MAX), ((route, u64::MAX), route));
        p.returns(
            "pack",
            (route, final_stop),
            ((route, final_stop), (final_stop, route)),
        );
    }
}

#[test]
fn trait_calls_share_the_explicitly_seeded_stream() {
    let p = Pair::new("extensions");
    let e = p.env();
    for byte in [0u8, 19, 255] {
        let seed = BytesN::from_array(e, &[byte; 32]);
        let a = p.compare("draw", (seed.clone(),)).unwrap();
        assert_eq!(p.compare("draw", (seed.clone(),)).unwrap(), a);
        let (_, range, bytes, _, _) = <(u64, u64, Bytes, BytesN<8>, u64)>::try_from_val(
            e,
            &Val::try_from_val(e, &a).unwrap(),
        )
        .unwrap();
        assert!((2..=20).contains(&range));
        assert_eq!(bytes.len(), 9);
        let ordered = vec![e, 1u32, 2, 2, 3, 4, 5, 6];
        let order = p.compare("order", (seed, ordered)).unwrap();
        let (first, second) =
            <(Vec<u32>, Vec<u32>)>::try_from_val(e, &Val::try_from_val(e, &order).unwrap())
                .unwrap();
        for v in [first, second] {
            let mut sorted = v.iter().collect::<std::vec::Vec<_>>();
            sorted.sort_unstable();
            assert_eq!(sorted, [1, 2, 2, 3, 4, 5, 6]);
        }
    }
}

#[test]
fn asserted_prices_use_the_sdk_map_macro_and_emit_the_same_contract_error() {
    let p = Pair::new("extensions");
    for n in [0u32, 17, u32::MAX - 1] {
        p.returns("tiers", (n,), map![p.env(), (1u32, n), (2u32, n + 1)]);
    }
    assert_eq!(
        p.compare("tiers", (u32::MAX,)),
        Err(soroban_sdk::Error::from_contract_error(3))
    );
}

#[test]
fn sdk_byte_conversions_preserve_order_and_separate_width_errors_from_tag_errors() {
    use soroban_sdk::xdr::ScErrorCode;
    let p = Pair::new("extensions");
    let e = p.env();
    for n in [0u32, 0x0102_0380, 0x8000_00ff, u32::MAX] {
        let head = n.to_be_bytes();
        let fixed = BytesN::<4>::from_array(e, &head);
        let suffix = Bytes::from_slice(e, &head[1..]);
        let raw: Val = fixed.into_val(e);
        p.returns("header", (n,), (fixed, suffix, raw, n));
        p.returns("inspect", (raw,), (Some(n), false, 0u32));
        p.returns("require_header", (raw,), n);
        p.returns("category", (n,), (n, true, true, false, true));
    }
    for size in [0, 3, 5, 32] {
        let b = Bytes::from_slice(e, &[7; 32][..size]);
        p.returns(
            "inspect",
            (b.clone(),),
            (None::<u32>, true, ScErrorCode::UnexpectedSize as u32),
        );
        p.rejects("require_header", (b,));
    }
    let non_bytes: [Val; 3] = [
        Val::VOID.into(),
        123u32.into_val(e),
        symbol_short!("head").into_val(e),
    ];
    for raw in non_bytes {
        p.returns(
            "inspect",
            (raw,),
            (None::<u32>, true, ScErrorCode::UnexpectedType as u32),
        );
        p.rejects("require_header", (raw,));
    }
    let text = soroban_sdk::String::from_str(e, "crème");
    p.returns(
        "labels",
        (),
        (text.clone(), Bytes::from_slice(e, "crème".as_bytes()), text),
    );
}

#[test]
fn symbol_prefixes_move_from_immediate_to_object_at_the_tenth_byte() {
    use soroban_sdk::xdr::{ScErrorCode, ScErrorType, ScVal};
    let p = Pair::new("extensions");
    let e = p.env();
    let alphabet = "_09AZaz_1234567890ABCDEFGHIJKLMNO";
    assert_eq!(alphabet.len(), 33);
    for checked in [false, true] {
        for n in 0u32..=32 {
            let expected = Symbol::new(e, &alphabet[..n as usize]);
            p.returns("prefix", (n, checked), (expected, n > 9));
        }
        let args = [ScVal::U32(33), ScVal::Bool(checked)];
        for guest in [&p.rust, &p.rattle] {
            let tx = guest.simulate(&guest.address, "prefix", &args, None);
            assert_eq!(
                tx.result,
                Err((ScErrorType::Value, ScErrorCode::InvalidInput).into())
            );
        }
        p.rejects("prefix", (33u32, checked));
        p.rejects("prefix", (u32::MAX, checked));
    }
}

#[test]
fn an_invalid_prefix_cannot_change_the_successful_approval_tag() {
    use soroban_sdk::xdr::{ScErrorCode, ScErrorType, ScVal};
    let p = Pair::new("extensions");
    p.returns(
        "approval_tag",
        (false,),
        (symbol_short!("authorize"), false),
    );
    for guest in [&p.rust, &p.rattle] {
        let tx = guest.simulate(&guest.address, "approval_tag", &[ScVal::Bool(true)], None);
        assert_eq!(
            tx.result,
            Err((ScErrorType::Value, ScErrorCode::InvalidInput).into())
        );
    }
    p.rejects("approval_tag", (true,));
}

#[test]
fn symbols_from_validated_utf8_still_reject_invalid_symbol_characters() {
    use soroban_sdk::BytesN;
    let p = Pair::new("extensions");
    for byte in 0u8..=127 {
        let bytes = [b'X', b'0', b'_', byte];
        let code = BytesN::from_array(p.env(), &bytes);
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            let expected = Symbol::new(p.env(), core::str::from_utf8(&bytes).unwrap());
            p.returns("ticket", (code,), expected);
        } else {
            p.rejects("ticket", (code,));
        }
    }
    for raw in [*b"a_bc", *b"09AZ", *b"Az_z"] {
        p.returns(
            "ticket",
            (BytesN::from_array(p.env(), &raw),),
            Symbol::new(p.env(), core::str::from_utf8(&raw).unwrap()),
        );
    }
    for raw in [
        *b"abc\xff",
        *b"\xc0\x80YZ",
        *b"\xf0\x9f\x98\x82",
        *b"A\xc3\xa9Z",
        *b"-123",
        *b"0!XX",
    ] {
        p.rejects("ticket", (BytesN::from_array(p.env(), &raw),));
    }
}

#[test]
fn dynamic_errors_are_lazy_and_keep_the_complete_contract_code() {
    let p = Pair::new("extensions");
    p.returns("demand", (true, u32::MAX), u32::MAX);
    for code in [0u32, 3, 99, u32::MAX - 1] {
        assert_eq!(
            p.compare("demand", (false, code)),
            Err(soroban_sdk::Error::from_contract_error(code + 1))
        );
    }
    for code in [0u32, 3, 99, u32::MAX] {
        p.returns("reject", (true, code), code);
        assert_eq!(
            p.compare("reject", (false, code)),
            Err(soroban_sdk::Error::from_contract_error(code))
        );
    }
    p.returns("limit", (10u32,), 10u32);
    assert_eq!(
        p.compare("limit", (11u32,)),
        Err(soroban_sdk::Error::from_contract_error(3))
    );
}
