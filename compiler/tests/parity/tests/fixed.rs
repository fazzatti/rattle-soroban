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
