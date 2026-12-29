use super::Pair;
use soroban_sdk::{testutils::Ledger, Bytes, Duration, String, Symbol, Timepoint};

#[test]
fn text_length_counts_encoded_bytes() {
    let p = Pair::new("values");
    let e = p.env();
    let greeting = String::from_str(e, "Olá, 世界");
    let raw = String::from_bytes(e, b"\xff\0");
    p.returns(
        "text",
        (String::from_str(e, "é🌌"),),
        (
            greeting.clone(),
            raw.clone(),
            Bytes::from_slice(e, "é🌌".as_bytes()),
            false,
            6u32,
        ),
    );
    p.returns(
        "text",
        (String::from_str(e, ""),),
        (greeting, raw, Bytes::new(e), true, 0u32),
    );
}

#[test]
fn copying_strings_keeps_raw_bytes_without_decoding() {
    let p = Pair::new("values");
    let s = String::from_bytes(p.env(), b"\x80\0ab");
    p.returns(
        "string_val",
        (s.clone(),),
        (s.clone(), s.clone(), s.to_bytes()),
    );
}

#[test]
fn copying_a_string_requires_an_exact_length() {
    let p = Pair::new("values");
    p.rejects("string_val", (String::from_str(p.env(), "wrong"),));
}

#[test]
fn short_and_object_symbols_have_the_same_value_views() {
    let p = Pair::new("values");
    let e = p.env();
    let a = Symbol::new(e, "A0_");
    let b = Symbol::new(e, "longer_than_nine");
    for name in [
        "",
        "ab",
        "123456789",
        "1234567890",
        "this_symbol_is_32_characters_123",
    ] {
        let s = Symbol::new(e, name);
        p.returns(
            "symbols",
            (s.clone(),),
            (a.clone(), b.clone(), s.clone(), s.clone(), s),
        );
    }
}

#[test]
fn timestamps_and_durations_round_trip_across_the_small_object_boundary() {
    let p = Pair::new("values");
    for n in [0u64, 1, (1 << 56) - 1, 1 << 56, u64::MAX] {
        p.returns(
            "clock",
            (n, !n),
            (
                Timepoint::from_unix(p.env(), n),
                Duration::from_seconds(p.env(), !n),
                n,
                !n,
            ),
        );
    }
}

#[test]
fn timestamp_views_and_ledger_time_use_the_same_environment() {
    let p = Pair::new("values");
    let at = Timepoint::from_unix(p.env(), u64::MAX);
    p.returns(
        "instant",
        (at.clone(),),
        (at.clone(), at.clone(), at, 1000u64),
    );
    p.rust.env.ledger().set_timestamp(u64::MAX);
    p.rattle.env.ledger().set_timestamp(u64::MAX);
    let at = Timepoint::from_unix(p.env(), 0);
    p.returns(
        "instant",
        (at.clone(),),
        (at.clone(), at.clone(), at, u64::MAX),
    );
}

#[test]
fn duration_views_read_the_network_identifier() {
    let p = Pair::new("values");
    p.rust.env.ledger().set_network_id([42; 32]);
    p.rattle.env.ledger().set_network_id([42; 32]);
    let d = Duration::from_seconds(p.env(), 1 << 56);
    p.returns(
        "period",
        (d.clone(),),
        (d.clone(), d.clone(), d, p.env().ledger().network_id()),
    );
}

#[test]
fn timepoint_cannot_be_passed_as_a_duration() {
    let p = Pair::new("values");
    p.rejects("period", (Timepoint::from_unix(p.env(), 1),));
}

#[test]
fn the_unit_tag_is_distinct_from_boolean_false() {
    let p = Pair::new("values");
    p.returns("classify", ((),), (true, false, false));
}

#[test]
fn the_true_tag_is_not_the_unsigned_integer_one() {
    let p = Pair::new("values");
    p.returns("classify", (true,), (false, true, false));
    p.returns("classify", (1u32,), (false, false, false));
}

#[test]
fn a_boxed_false_is_not_an_absent_value() {
    let p = Pair::new("values");
    p.returns("classify", (false,), (false, false, true));
    p.returns("classify", (0u64,), (false, false, false));
}

#[test]
fn an_object_handle_cannot_be_mistaken_for_a_boolean_or_unit() {
    let p = Pair::new("values");
    p.returns("classify", (i128::MIN,), (false, false, false));
    p.returns("classify", (Bytes::new(p.env()),), (false, false, false));
}

#[test]
fn canonical_immediates_keep_the_signed_tag_and_value() {
    let p = Pair::new("values");
    for (n, i, b) in [
        (0u32, 0i32, false),
        (u32::MAX, i32::MIN, true),
        (9, i32::MAX, true),
    ] {
        p.returns("immediates", (n, i, b), (n, i, b, ()));
        p.returns("represent", (n,), (true, false, true, false, false, true));
    }
}

#[test]
fn inspect_including_invalid_payloads_without_returning_forged_handles() {
    use soroban_sdk::Val;
    let p = Pair::new("values");
    let check = |bits: u64, other: u64| {
        let val = Val::from_payload(bits);
        p.returns(
            "inspect",
            (bits, other),
            (
                bits,
                val.get_tag() as u32,
                val.is_object(),
                val.is_good(),
                bits == other,
            ),
        );
    };
    for tag in 0..=255 {
        check(tag, tag);
        check(!255 | tag, tag);
    }
    for code in [0u64, 9, 10, u32::MAX as u64] {
        for kind in [0u64, 1, 9, 10, 0x00ff_ffff] {
            check(code << 32 | kind << 8 | 3, 3);
        }
    }
    for n in [1u64 << 32, 1 << 56, (1 << 62) - 256, 1 << 62] {
        for tag in [0, 2, 4, 5, 14, 64, 79] {
            check(n | tag, n | tag);
        }
    }
}
