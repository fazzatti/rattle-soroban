//! A Soroban Vec or Map can contain values that do not match its declared
//! element type. These inputs are assembled as Val containers on purpose.
use super::Pair;
use soroban_sdk::{map, vec, IntoVal, Map, Val, Vec};

#[test]
fn absent_item_is_successful_none() {
    let p = Pair::new("fallible");
    p.returns(
        "checked",
        (Vec::<u32>::new(p.env()), 0u32),
        (true, None::<u32>, false, false),
    );
}

#[test]
fn checked_get_distinguishes_a_bad_tag_from_absence() {
    let p = Pair::new("fallible");
    let e = p.env();
    let v: Vec<Val> = vec![e, true.into_val(e), 2u32.into_val(e), 0i32.into_val(e)];
    p.returns("checked", (&v, 0u32), (false, Some(99u32), true, true));
    p.returns("checked", (&v, 1u32), (true, Some(2u32), true, true));
    p.returns("checked", (&v, 3u32), (true, None::<u32>, true, true));
}

#[test]
fn a_present_void_is_a_conversion_error_for_u32() {
    let p = Pair::new("fallible");
    let v: Vec<Val> = vec![p.env(), ().into_val(p.env())];
    p.returns("checked", (v, 0u32), (false, Some(99u32), true, true));
}

#[test]
fn unchecked_still_recovers_from_conversion_errors() {
    let p = Pair::new("fallible");
    let e = p.env();
    let v: Vec<Val> = vec![e, (-1i32).into_val(e), 2u32.into_val(e), true.into_val(e)];
    p.returns("unchecked", (&v, 0u32), (51u32, 52u32, 53u32));
    p.returns("unchecked", (&v, 1u32), (51u32, 2u32, 53u32));
}

#[test]
fn unchecked_access_cannot_recover_from_missing_index() {
    let p = Pair::new("fallible");
    p.rejects("unchecked", (vec![p.env(), 3u32], 1u32));
}

#[test]
fn failed_conversion_does_not_pop_the_bad_value() {
    let p = Pair::new("fallible");
    let e = p.env();
    let v: Vec<Val> = vec![e, true.into_val(e), 2u32.into_val(e)];
    p.returns(
        "pop",
        (v.clone(),),
        (Some(77u32), Some(2u32), vec![e, true]),
    );
    p.returns("take", (v,), (2u32, 70u32, vec![e, true]));
}

#[test]
fn failing_both_ends_preserves_the_entire_vector() {
    let p = Pair::new("fallible");
    let v = vec![p.env(), false, true];
    p.returns("pop", (v.clone(),), (Some(77u32), Some(88u32), v.clone()));
    p.returns("take", (v.clone(),), (80u32, 70u32, v));
}

#[test]
fn checked_pops_distinguish_absence_from_failed_conversion() {
    let p = Pair::new("fallible");
    let v = vec![p.env(), 5u32];
    p.returns(
        "pop",
        (v,),
        (Some(5u32), None::<u32>, Vec::<u32>::new(p.env())),
    );
}

#[test]
fn a_successful_pop_updates_the_receiver_before_the_next_call() {
    let p = Pair::new("fallible");
    let v = vec![p.env(), 4u32, 1, 5];
    p.returns("take", (v,), (5u32, 4u32, vec![p.env(), 1u32]));
}

#[test]
fn checked_map_distinguishes_missing_wrong_and_valid_values() {
    let p = Pair::new("fallible");
    let e = p.env();
    let m: Map<u32, Val> = map![e, (5u32, false.into_val(e)), (2u32, 8u32.into_val(e))];
    p.returns("lookup", (&m, 9u32), (false, None::<u32>));
    p.returns("lookup", (&m, 5u32), (true, Some(77u32)));
    p.returns("lookup", (&m, 2u32), (false, Some(8u32)));
}

#[test]
fn unchecked_map_only_recovers_from_wrong_types() {
    let p = Pair::new("fallible");
    p.returns("at", (map![p.env(), (1u32, true)], 1u32), 91u32);
    p.returns("at", (map![p.env(), (1u32, 7u32)], 1u32), 7u32);
    p.rejects("at", (Map::<u32, u32>::new(p.env()), 1u32));
}

#[test]
fn fallible_iteration_continues_after_wrong_elements() {
    let p = Pair::new("fallible");
    let e = p.env();
    let v: Vec<Val> = vec![
        e,
        1u32.into_val(e),
        (-2i32).into_val(e),
        true.into_val(e),
        3u32.into_val(e),
    ];
    p.returns("count", (v,), (2u32, 2u32));
}

#[test]
fn fallible_map_iteration_checks_both_key_and_value_tags() {
    let p = Pair::new("fallible");
    let e = p.env();
    let m: Map<Val, Val> = map![
        e,
        (1u32.into_val(e), 3u32.into_val(e)),
        (false.into_val(e), 0u32.into_val(e)),
        (2u32.into_val(e), false.into_val(e))
    ];
    p.returns("entries", (m,), (1u32, 2u32));
}

#[test]
fn binary_search_reports_membership_and_insertion_points() {
    let p = Pair::new("fallible");
    let v = vec![p.env(), 2u32, 5, 8];
    p.returns("locate", (&v, 1u32), (false, 0u32));
    p.returns("locate", (&v, 5u32), (true, 1u32));
    p.returns("locate", (&v, 7u32), (false, 2u32));
    p.returns("locate", (&v, 9u32), (false, 3u32));
    p.returns("locate", (Vec::<u32>::new(p.env()), 0u32), (false, 0u32));
}

#[test]
fn valid_key_value_pairs_keep_their_original_payloads() {
    let p = Pair::new("fallible");
    let e = p.env();
    let m: Map<Val, Val> = map![
        e,
        (7u32.into_val(e), 4u32.into_val(e)),
        (8u32.into_val(e), false.into_val(e)),
        (false.into_val(e), 1u32.into_val(e)),
        (9u32.into_val(e), 12u32.into_val(e))
    ];
    p.returns("accepted", (m,), 32u32);
}

#[test]
fn a_matching_vector_item_keeps_its_typed_value() {
    let p = Pair::new("fallible");
    let e = p.env();
    let v: Vec<Val> = vec![
        e,
        7u32.into_val(e),
        false.into_val(e),
        2u32.into_val(e),
        ().into_val(e),
    ];
    p.returns("parse", (v,), 9u32);
}

#[test]
fn unwrapping_the_search_error_traps_on_an_exact_match() {
    let p = Pair::new("fallible");
    let v = vec![p.env(), 7u32, 9u32];
    p.returns("insertion", (&v, 8u32), 1u32);
    p.rejects("insertion", (&v, 9u32));
}

#[test]
fn unwrapping_a_conversion_checks_the_flag_before_the_payload() {
    let p = Pair::new("fallible");
    p.returns("first", (vec![p.env(), 9u32],), Some(9u32));
    p.returns("first", (Vec::<u32>::new(p.env()),), None::<u32>);
    p.rejects("first", (vec![p.env(), false],));
}
