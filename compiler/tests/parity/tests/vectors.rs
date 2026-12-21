use super::Pair;
use soroban_sdk::{vec, Vec};

#[test]
fn popping_both_ends_preserves_the_middle_snapshot() {
    let p = Pair::new("vectors");
    let e = p.env();
    p.returns(
        "ends",
        (vec![e, 3u32, 6, 9],),
        (Some(3u32), vec![e, 6u32, 9], Some(9u32), vec![e, 6u32]),
    );
}

#[test]
fn popping_the_only_element_leaves_no_back() {
    let p = Pair::new("vectors");
    let e = p.env();
    p.returns(
        "ends",
        (vec![e, 0u32],),
        (
            Some(0u32),
            Vec::<u32>::new(e),
            None::<u32>,
            Vec::<u32>::new(e),
        ),
    );
}

#[test]
fn two_pops_on_empty_return_none() {
    let p = Pair::new("vectors");
    let empty = Vec::<u32>::new(p.env());
    p.returns(
        "ends",
        (empty.clone(),),
        (None::<u32>, empty.clone(), None::<u32>, empty),
    );
}

#[test]
fn unchecked_pops_return_the_removed_elements_in_order() {
    let p = Pair::new("vectors");
    let e = p.env();
    p.returns(
        "take",
        (vec![e, 9u32, 7, 1, 3],),
        (3u32, 9u32, vec![e, 7u32, 1]),
    );
}

#[test]
fn unchecked_pop_of_the_last_missing_element_traps() {
    let p = Pair::new("vectors");
    p.rejects("take", (vec![p.env(), 0u32],));
}

#[test]
fn checked_access_distinguishes_zero_and_absence() {
    let p = Pair::new("vectors");
    let e = p.env();
    p.returns(
        "bounds",
        (Vec::<u32>::new(e), 0u32),
        (true, 0u32, None::<u32>, None::<u32>, None::<u32>),
    );
    p.returns(
        "bounds",
        (vec![e, 0u32, 9], u32::MAX),
        (false, 2u32, Some(0u32), Some(9u32), None::<u32>),
    );
    p.returns(
        "bounds",
        (vec![e, 0u32], 0u32),
        (false, 1u32, Some(0u32), Some(0u32), Some(0u32)),
    );
}

#[test]
fn unchecked_access_reads_in_range() {
    let p = Pair::new("vectors");
    p.returns("at", (vec![p.env(), 0u32, 5, 9], 1u32), (0u32, 5u32, 9u32));
}

#[test]
fn unchecked_access_traps_at_length() {
    let p = Pair::new("vectors");
    p.rejects("at", (vec![p.env(), 1u32], 1u32));
}

#[test]
fn remove_ignores_a_missing_index_and_does_not_change_a_clone() {
    let p = Pair::new("vectors");
    let e = p.env();
    let original = vec![e, 5u32, 1, 5, 3];
    p.returns(
        "edit",
        (5u32, 0u32),
        (original.clone(), vec![e, 1u32, 5, 3]),
    );
    p.returns("edit", (5u32, 4u32), (original.clone(), original));
}

#[test]
fn unchecked_remove_reindexes_the_suffix() {
    let p = Pair::new("vectors");
    let e = p.env();
    p.returns("erase", (vec![e, 7u32, 3, 5], 1u32), vec![e, 7u32, 5]);
}

#[test]
fn unchecked_remove_propagates_the_host_error() {
    let p = Pair::new("vectors");
    p.rejects("erase", (Vec::<u32>::new(p.env()), 0u32));
}

#[test]
fn search_observes_duplicate_values_and_misses() {
    let p = Pair::new("vectors");
    let v = vec![p.env(), 2u32, 1, 2, 2, 3];
    p.returns("find", (v.clone(), 2u32), (true, Some(0u32), Some(3u32)));
    p.returns("find", (v, 7u32), (false, None::<u32>, None::<u32>));
}

#[test]
fn constructors_and_extensions_keep_order() {
    let p = Pair::new("vectors");
    p.returns("combine", (9u32,), vec![p.env(), 9u32, 1, 2, 9, 9, 3, 4, 9]);
}

#[test]
fn inclusive_ranges_keep_the_last_element() {
    let p = Pair::new("vectors");
    let e = p.env();
    p.returns(
        "cut",
        (vec![e, 3u32, 5, 7, 9], 1u32, 3u32),
        (
            vec![e, 3u32],
            vec![e, 5u32, 7, 9],
            vec![e, 5u32, 7],
            vec![e, 5u32, 7, 9],
        ),
    );
}

#[test]
fn reversed_ranges_trap() {
    let p = Pair::new("vectors");
    p.rejects("cut", (vec![p.env(), 1u32, 2], 2u32, 1u32));
}

#[test]
fn inclusive_range_past_end_traps() {
    let p = Pair::new("vectors");
    p.rejects("cut", (vec![p.env(), 1u32, 2], 0u32, 2u32));
}

#[test]
fn iteration_accumulates_without_truncating() {
    let p = Pair::new("vectors");
    let v = Vec::from_array(p.env(), [u32::MAX; 8]);
    p.returns("total", (v,), 8 * u32::MAX as u64);
}

#[test]
fn iteration_over_bound_fails_in_both_guests() {
    let p = Pair::new("vectors");
    let v = Vec::from_array(p.env(), [0u32; 9]);
    p.rejects("total", (v,));
}

#[test]
fn vector_value_views_preserve_the_wire_encoding() {
    let p = Pair::new("vectors");
    let v = vec![p.env(), u32::MAX, 0];
    p.returns("views", (v.clone(),), (v.clone(), v.clone(), v));
}

#[test]
fn concatenation_preserves_empty_pages_and_item_order() {
    let p = Pair::new("vectors");
    let e = p.env();
    let pages = vec![
        e,
        vec![e, 7u32, 3],
        Vec::<u32>::new(e),
        vec![e, 1u32, 2],
        vec![e, 2u32],
    ];
    p.returns("flatten", (pages,), vec![e, 7u32, 3, 1, 2, 2]);
    p.returns("flatten", (Vec::<Vec<u32>>::new(e),), Vec::<u32>::new(e));
}

#[test]
fn concatenation_checks_the_type_of_each_page() {
    let p = Pair::new("vectors");
    p.rejects("flatten", (vec![p.env(), 1u32],));
}
