use crate::Guest;
use soroban_sdk::{xdr::ToXdr, Bytes, String, Symbol};

#[test]
fn serializing_an_amount_matches_the_sdk_wire_encoding() {
    let g = Guest::new();
    let amount = i128::MIN + 17;
    let encoded = g.call::<Bytes>("serialize_to_bytes", (amount,));
    assert_eq!(encoded, amount.to_xdr(&g.env));
    assert_eq!(g.call::<i128>("deserialize_from_bytes", (encoded,)), amount);
}

#[test]
fn byte_buffer_edits_preserve_the_original_input() {
    let g = Guest::new();
    let empty = g.call::<Bytes>("bytes_new", ());
    let single = g.call::<Bytes>("bytes_push", (&empty, 254u32));
    let a = g.call::<Bytes>("bytes_insert", (&single, 0u32, 12u32));
    let b = g.call::<Bytes>("bytes_put", (&a, 1u32, 255u32));
    assert_eq!(g.call::<u32>("bytes_front", (&b,)), 12);
    assert_eq!(g.call::<u32>("bytes_back", (&b,)), 255);
    assert_eq!(g.call::<u32>("bytes_get", (&a, 1u32)), 254);
    let combined = g.call::<Bytes>("bytes_append", (&a, &b));
    assert_eq!(g.call::<u32>("bytes_len", (&combined,)), 4);
    assert_eq!(g.call::<Bytes>("bytes_slice", (combined, 2u32, 4u32)), b);
    assert_eq!(g.call::<Bytes>("bytes_del", (&a, 0u32)), single);
    assert_eq!(g.call::<Bytes>("bytes_pop", (single,)), empty);
}

#[test]
fn memory_buffers_pass_offsets_and_lengths_in_bytes() {
    let g = Guest::new();
    let data = Bytes::from_array(&g.env, &[1, 2, 3, 4]);
    g.call::<()>("bytes_copy_to_linear_memory", (&data, 1u32, 128u32, 2u32));
    let zero = g.call::<Bytes>("bytes_new_from_linear_memory", (128u32, 2u32));
    assert_eq!(zero, Bytes::from_array(&g.env, &[0, 0]));
    let edited = g.call::<Bytes>("bytes_copy_from_linear_memory", (&data, 1u32, 128u32, 2u32));
    assert_eq!(edited, Bytes::from_array(&g.env, &[1, 0, 0, 4]));
}

#[test]
fn text_byte_lengths_and_utf8_round_trip() {
    let g = Guest::new();
    let s = String::from_str(&g.env, "Stellar ✨");
    let raw = g.call::<Bytes>("string_to_bytes", (&s,));
    assert_eq!(raw, Bytes::from_slice(&g.env, "Stellar ✨".as_bytes()));
    assert_eq!(g.call::<String>("bytes_to_string", (&raw,)), s);
    assert_eq!(g.call::<u32>("string_len", (&s,)), 11);
    g.call::<()>("string_copy_to_linear_memory", (&s, 0u32, 512u32, 11u32));
    let zeros = g.call::<String>("string_new_from_linear_memory", (512u32, 3u32));
    assert_eq!(zeros, String::from_str(&g.env, "\0\0\0"));
}

#[test]
fn a_long_symbol_uses_a_host_object_and_an_empty_symbol_matches_an_empty_slice() {
    let g = Guest::new();
    let key = Symbol::new(&g.env, "deposit_event");
    assert_eq!(g.call::<u32>("symbol_len", (&key,)), 13);
    g.call::<()>("symbol_copy_to_linear_memory", (&key, 0u32, 512u32, 13u32));
    let empty = g.call::<Symbol>("symbol_new_from_linear_memory", (512u32, 0u32));
    assert_eq!(empty, Symbol::new(&g.env, ""));
    assert_eq!(
        g.call::<u32>("symbol_index_in_linear_memory", (empty, 0u32, 1u32)),
        0
    );
}
