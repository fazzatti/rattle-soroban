use super::Pair;
use soroban_sdk::{Bytes, BytesN, String};

#[test]
fn edits_preserve_byte_order_and_truncate_to_the_low_byte() {
    let p = Pair::new("buffer");
    p.returns(
        "compose",
        (0x1234_5656u32,),
        Bytes::from_slice(p.env(), &[0x56, 10, 21, 30, 2, 2, 97, 98]),
    );
}

#[test]
fn splice_handles_beginning_middle_and_end() {
    let p = Pair::new("buffer");
    let bytes = |s| Bytes::from_slice(p.env(), s);
    p.returns("splice", (bytes(b"AB"), 0u32), bytes(b"\x01\x02yzxAB"));
    p.returns("splice", (bytes(b"AB"), 1u32), bytes(b"A\x01\x02yzxB"));
    p.returns("splice", (bytes(b"AB"), 2u32), bytes(b"AB\x01\x02yzx"));
}

#[test]
fn splice_past_the_end_propagates_the_host_error() {
    let p = Pair::new("buffer");
    p.rejects("splice", (Bytes::new(p.env()), 1u32));
}

#[test]
fn copy_overwrites_the_requested_window_preserving_the_suffix() {
    let p = Pair::new("buffer");
    p.returns(
        "overwrite",
        (Bytes::from_slice(p.env(), b"test"), 1u32),
        Bytes::from_slice(p.env(), b"t\xff\x03t"),
    );
}

#[test]
fn copy_zero_fills_the_gap_after_the_end() {
    let p = Pair::new("buffer");
    p.returns(
        "overwrite",
        (Bytes::from_slice(p.env(), b"A"), 3u32),
        Bytes::from_slice(p.env(), b"A\0\0\xff\x03"),
    );
}

#[test]
fn copy_checks_the_end_offset_for_overflow() {
    let p = Pair::new("buffer");
    p.rejects("overwrite", (Bytes::new(p.env()), u32::MAX));
}

#[test]
fn copy_into_an_exact_array_preserves_embedded_zeroes() {
    let p = Pair::new("buffer");
    p.returns(
        "copy",
        (Bytes::from_slice(p.env(), b"a\0bc"),),
        BytesN::from_array(p.env(), b"a\0bc"),
    );
}

#[test]
fn copy_into_a_longer_slice_is_rejected() {
    let p = Pair::new("buffer");
    p.rejects("copy", (Bytes::from_slice(p.env(), b"abc"),));
}

#[test]
fn buffer_exposes_only_initialized_bytes() {
    let p = Pair::new("buffer");
    let b = Bytes::from_slice(p.env(), b"hi");
    p.returns("buffer", (b.clone(),), b);
    let full = Bytes::from_slice(p.env(), b"full");
    p.returns("buffer", (full.clone(),), full);
}

#[test]
fn fixed_buffer_rejects_longer_input() {
    let p = Pair::new("buffer");
    p.rejects("buffer", (Bytes::from_slice(p.env(), b"abcde"),));
}

#[test]
fn removal_distinguishes_a_missing_index() {
    let p = Pair::new("buffer");
    let b = Bytes::from_slice(p.env(), b"abc");
    p.returns(
        "discard",
        (b.clone(), 1u32),
        (false, Bytes::from_slice(p.env(), b"ac")),
    );
    p.returns("discard", (b.clone(), 3u32), (true, b));
}

#[test]
fn unchecked_pop_after_erase_returns_the_removed_byte() {
    let p = Pair::new("buffer");
    p.returns(
        "extract",
        (Bytes::from_slice(p.env(), b"abc"), 2u32),
        (Bytes::from_slice(p.env(), b"a"), 98u32),
    );
}

#[test]
fn unchecked_pop_rejects_an_empty_intermediate_buffer() {
    let p = Pair::new("buffer");
    p.rejects("extract", (Bytes::from_slice(p.env(), b"a"), 0u32));
}

#[test]
fn pop_uses_default_only_for_the_empty_buffer() {
    let p = Pair::new("buffer");
    p.returns("pop", (Bytes::new(p.env()),), (Bytes::new(p.env()), 7u32));
    p.returns(
        "pop",
        (Bytes::from_slice(p.env(), &[0]),),
        (Bytes::new(p.env()), 0u32),
    );
}

#[test]
fn checked_access_defaults_only_for_absent_bytes() {
    let p = Pair::new("buffer");
    p.returns(
        "inspect",
        (Bytes::new(p.env()), 0u32),
        (true, 0u32, 1u32, 2u32, 3u32),
    );
    p.returns(
        "inspect",
        (Bytes::from_slice(p.env(), &[0, 255]), 1u32),
        (false, 2u32, 0u32, 255u32, 255u32),
    );
}

#[test]
fn unchecked_access_reads_high_bytes() {
    let p = Pair::new("buffer");
    p.returns(
        "at",
        (Bytes::from_slice(p.env(), &[255, 129, 1]), 1u32),
        (255u32, 129u32, 1u32),
    );
}

#[test]
fn unchecked_access_rejects_an_empty_buffer() {
    let p = Pair::new("buffer");
    p.rejects("at", (Bytes::new(p.env()), 0u32));
}

#[test]
fn prefix_slicing_preserves_zero_length_and_interior_cuts() {
    let p = Pair::new("buffer");
    let b = Bytes::from_slice(p.env(), b"hello");
    p.returns("cut", (b.clone(), 0u32), Bytes::new(p.env()));
    p.returns("cut", (b, 3u32), Bytes::from_slice(p.env(), b"hel"));
}

#[test]
fn bounded_iteration_accumulates_bytes_as_unsigned() {
    let p = Pair::new("buffer");
    p.returns("sum", (Bytes::from_slice(p.env(), &[255; 8]),), 2040u32);
}

#[test]
fn converting_bytes_to_string_does_not_require_utf8() {
    let p = Pair::new("buffer");
    let b = Bytes::from_slice(p.env(), b"a\xff");
    p.returns(
        "views",
        (b.clone(),),
        (b.clone(), b, String::from_bytes(p.env(), b"a\xff")),
    );
}
