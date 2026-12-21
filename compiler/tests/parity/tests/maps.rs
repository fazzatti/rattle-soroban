use super::Pair;
use soroban_sdk::{map, vec, Map};

#[test]
fn repeated_keys_replace_in_place_and_iteration_is_sorted() {
    let p = Pair::new("maps");
    let e = p.env();
    p.returns(
        "construct",
        (-5i32,),
        (
            map![e, (2u32, -5i32), (3u32, -2), (4u32, -5)],
            vec![e, 2u32, 3, 4],
            vec![e, -5i32, -2, -5],
        ),
    );
}

#[test]
fn absent_key_is_distinct_from_a_zero_value() {
    let p = Pair::new("maps");
    let m = map![p.env(), (u32::MAX, 0i32)];
    p.returns(
        "lookup",
        (m.clone(), u32::MAX),
        (false, 1u32, true, Some(0i32)),
    );
    p.returns("lookup", (m, 0u32), (false, 1u32, false, None::<i32>));
    p.returns(
        "lookup",
        (Map::<u32, i32>::new(p.env()), 0u32),
        (true, 0u32, false, None::<i32>),
    );
}

#[test]
fn unchecked_lookup_returns_the_signed_minimum() {
    let p = Pair::new("maps");
    p.returns(
        "indexing",
        (map![p.env(), (4u32, i32::MIN)], 4u32),
        i32::MIN,
    );
}

#[test]
fn unchecked_lookup_rejects_missing_keys() {
    let p = Pair::new("maps");
    p.rejects("indexing", (map![p.env(), (4u32, 1i32)], 7u32));
}

#[test]
fn checked_remove_reports_presence_and_updates_the_receiver() {
    let p = Pair::new("maps");
    let m = map![p.env(), (3u32, 7i32), (1u32, -1)];
    p.returns(
        "take",
        (m.clone(), 3u32),
        (true, map![p.env(), (1u32, -1i32)]),
    );
    p.returns("take", (m.clone(), 0u32), (false, m));
}

#[test]
fn unchecked_remove_clears_the_last_key() {
    let p = Pair::new("maps");
    p.returns(
        "erase",
        (map![p.env(), (4u32, -3i32)], 4u32),
        Map::<u32, i32>::new(p.env()),
    );
}

#[test]
fn unchecked_remove_fails_on_an_empty_map() {
    let p = Pair::new("maps");
    p.rejects("erase", (Map::<u32, i32>::new(p.env()), 4u32));
}

#[test]
fn reversing_duplicate_values_keeps_the_largest_source_key() {
    let p = Pair::new("maps");
    let e = p.env();
    p.returns(
        "transform",
        (map![e, (7u32, 5i32), (2u32, -2), (1u32, 5)],),
        map![e, (-2i32, 2u32), (5i32, 7)],
    );
}

#[test]
fn map_value_views_preserve_the_wire_encoding() {
    let p = Pair::new("maps");
    let m = map![p.env(), (4u32, -5i32)];
    p.returns("views", (m.clone(),), (m.clone(), m));
}
