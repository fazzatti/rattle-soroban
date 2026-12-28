use super::Pair;
use soroban_sdk::{Bytes, BytesN};

#[test]
fn updating_a_clone_keeps_the_original_intact() {
    let p = Pair::new("fixed");
    let b = BytesN::from_array(p.env(), b"ratt");
    p.returns(
        "update",
        (b.clone(), 3u32, 0x165u32),
        (b, BytesN::from_array(p.env(), b"rate")),
    );
}

#[test]
fn updates_cannot_extend_a_fixed_array() {
    let p = Pair::new("fixed");
    p.rejects("update", (BytesN::from_array(p.env(), b"ratt"), 4u32, 1u32));
}

#[test]
fn checked_access_returns_default_beyond_array_end() {
    let p = Pair::new("fixed");
    let data = BytesN::from_array(p.env(), &[0, 1, 254, 255]);
    p.returns(
        "inspect",
        (data.clone(), 2u32),
        (false, 4u32, 0u32, 254u32, 255u32),
    );
    p.returns(
        "inspect",
        (data, u32::MAX),
        (false, 4u32, 0u32, 7u32, 255u32),
    );
}

#[test]
fn unchecked_access_reads_both_endpoints() {
    let p = Pair::new("fixed");
    p.returns(
        "at",
        (BytesN::from_array(p.env(), b"0123"), 1u32),
        (48u32, 49u32, 51u32),
    );
}

#[test]
fn unchecked_access_traps_at_the_array_length() {
    let p = Pair::new("fixed");
    p.rejects("at", (BytesN::from_array(p.env(), b"0123"), 4u32));
}

#[test]
fn malformed_fixed_length_is_rejected_at_the_entry_point() {
    let p = Pair::new("fixed");
    p.rejects("at", (Bytes::from_slice(p.env(), b"123"), 1u32));
}

#[test]
fn iteration_visits_each_byte_once() {
    let p = Pair::new("fixed");
    p.returns("sum", (BytesN::from_array(p.env(), &[255; 4]),), 1020u32);
}

#[test]
fn stack_array_round_trip_keeps_zeroes() {
    let p = Pair::new("fixed");
    let b = BytesN::from_array(p.env(), b"\0a\0b");
    p.returns("arrays", (b.clone(),), (b.clone(), b));
}

#[test]
fn fixed_and_variable_byte_views_encode_the_same_bytes() {
    let p = Pair::new("fixed");
    let b = BytesN::from_array(p.env(), b"wire");
    p.returns(
        "views",
        (b.clone(),),
        (b.clone(), b.clone(), b.clone(), b.clone(), b),
    );
}

#[test]
fn fallible_byte_conversions_accept_only_the_exact_length() {
    let p = Pair::new("fixed");
    for n in [0, 1, 3, 4, 5, 31, 32, 33] {
        let input = Bytes::from_slice(p.env(), &[0x80u8; 33][..n]);
        let expected = n == 32;
        p.returns("widths", (&input,), (expected, expected, expected, n == 0));
        if n == 4 {
            let fixed = BytesN::from_array(p.env(), &[0x80u8; 4]);
            p.returns(
                "header",
                (&input,),
                (Some(fixed.clone()), Some(0x8080_8080u32)),
            );
            p.returns("checked", (&input,), fixed);
        } else {
            p.returns("header", (&input,), (None::<BytesN<4>>, None::<u32>));
            p.rejects("checked", (&input,));
        }
    }
}

#[test]
fn fixed_bytes_copy_in_network_order_without_losing_leading_zeroes() {
    let p = Pair::new("fixed");
    for raw in [[0, 0, 1, 2], [0xff, 0x7f, 1, 0], [0, 0, 0, 0]] {
        let data = BytesN::from_array(p.env(), &raw);
        let code = u32::from_be_bytes(raw);
        let bytes = Bytes::from_slice(p.env(), &raw);
        p.returns("stamp", (&data,), (&bytes, code, code, &bytes));
        p.returns("header", (&bytes,), (Some(data), Some(code)));
    }
}

#[test]
fn text_and_raw_bytes_keep_the_utf8_sequence() {
    let p = Pair::new("fixed");
    for text in ["", "A\0B", "contratación", "🪐"] {
        let bytes = Bytes::from_slice(p.env(), text.as_bytes());
        let s = soroban_sdk::String::from_str(p.env(), text);
        p.returns("text", (&bytes,), (&s, &bytes, &s));
    }
}
