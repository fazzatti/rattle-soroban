use crate::Guest;
use soroban_sdk::{vec, Map, Symbol, Vec};

#[test]
fn map_keys_and_values_share_a_stable_sorted_order() {
    let g = Guest::new();
    let e = &g.env;
    type Prices = Map<u32, i128>;
    let empty = g.call::<Prices>("map_new", ());
    let first = g.call::<Prices>("map_put", (&empty, 3u32, 33i128));
    let full = g.call::<Prices>("map_put", (&first, 1u32, 11i128));
    assert_eq!(g.call::<u32>("map_len", (&full,)), 2);
    assert_eq!(g.call::<i128>("map_get", (&full, 3u32)), 33);
    assert_eq!(g.call::<u32>("map_key_by_pos", (&full, 0u32)), 1);
    assert_eq!(g.call::<i128>("map_val_by_pos", (&full, 0u32)), 11);
    assert_eq!(
        g.call::<Vec<u32>>("map_keys", (&full,)),
        vec![e, 1u32, 3u32]
    );
    assert_eq!(
        g.call::<Vec<i128>>("map_values", (&full,)),
        vec![e, 11i128, 33i128]
    );
    let reduced = g.call::<Prices>("map_del", (&full, 1u32));
    assert_eq!(reduced, first);
    assert!(!g.call::<bool>("map_has", (&reduced, 1u32)));
    assert!(empty.is_empty());
}

#[test]
fn map_buffers_unpack_to_guest_memory() {
    let g = Guest::new();
    let map = g.call::<Map<Symbol, bool>>("map_new_from_linear_memory", (0u32, 8u32, 1u32));
    assert_eq!(map.get(Symbol::new(&g.env, "")), Some(false));
    g.call::<()>("map_unpack_to_linear_memory", (map, 0u32, 8u32, 1u32));
}

#[test]
fn sparse_map_buffers_keep_a_false_value() {
    let g = Guest::new();
    let map = g.call::<Map<Symbol, bool>>("sparse_map_new_from_linear_memory", (0u32, 8u32, 1u32));
    assert_eq!(map.get(Symbol::new(&g.env, "")), Some(false));
    g.call::<()>(
        "sparse_map_unpack_to_linear_memory",
        (map, 0u32, 8u32, 1u32),
    );
}

#[test]
fn the_guest_can_edit_both_ends_without_mutating_an_input_vector() {
    let g = Guest::new();
    let e = &g.env;
    let empty = g.call::<Vec<u32>>("vec_new", ());
    let back = g.call::<Vec<u32>>("vec_push_back", (&empty, 31u32));
    let pair = g.call::<Vec<u32>>("vec_push_front", (&back, 10u32));
    let three = g.call::<Vec<u32>>("vec_insert", (&pair, 1u32, 20u32));
    let sorted = g.call::<Vec<u32>>("vec_put", (&three, 2u32, 30u32));
    assert_eq!(g.call::<u32>("vec_front", (&sorted,)), 10);
    assert_eq!(g.call::<u32>("vec_back", (&sorted,)), 30);
    assert_eq!(g.call::<u32>("vec_get", (&sorted, 1u32)), 20);
    assert_eq!(g.call::<u32>("vec_len", (&sorted,)), 3);
    let deleted = g.call::<Vec<u32>>("vec_del", (&sorted, 1u32));
    assert_eq!(deleted, vec![e, 10u32, 30u32]);
    assert_eq!(g.call::<Vec<u32>>("vec_pop_front", (&pair,)), back);
    assert_eq!(g.call::<Vec<u32>>("vec_pop_back", (&pair,)), vec![e, 10u32]);
    assert_eq!(pair, vec![e, 10u32, 31u32]);
    assert!(empty.is_empty());
}

#[test]
fn vector_searches_distinguish_the_first_and_last_matching_index() {
    let g = Guest::new();
    let v = vec![&g.env, 1u32, 2u32, 3u32];
    let twice = g.call::<Vec<u32>>("vec_append", (&v, &v));
    assert_eq!(g.call::<Vec<u32>>("vec_slice", (&twice, 3u32, 6u32)), v);
    assert_eq!(
        g.call::<Option<u32>>("vec_first_index_of", (&twice, 2u32)),
        Some(1)
    );
    assert_eq!(
        g.call::<Option<u32>>("vec_last_index_of", (&twice, 2u32)),
        Some(4)
    );
    assert_eq!(
        g.call::<u64>("vec_binary_search", (&v, 3u32)),
        (1u64 << 32) | 2
    );
    assert_eq!(g.call::<u64>("vec_binary_search", (&v, 4u32)), 3);
}

#[test]
fn guest_memory_is_zero_initialized_and_can_receive_a_vector() {
    let g = Guest::new();
    let items = g.call::<Vec<bool>>("vec_new_from_linear_memory", (128u32, 2u32));
    assert_eq!(items, vec![&g.env, false, false]);
    g.call::<()>("vec_unpack_to_linear_memory", (items, 128u32, 2u32));
}
