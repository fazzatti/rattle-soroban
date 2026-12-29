use super::Pair;
use soroban_sdk::{vec, IntoVal, Val, Vec};

#[test]
fn partially_consumed_ranges_slice_the_remaining_elements() {
    let p = Pair::new("vectors");
    let e = p.env();
    let data = vec![e, 9u32, 2, 6, 1];
    p.returns("rest", (&data, 0u32, 2u32), vec![e, 2u32, 6]);
    p.returns("rest", (&data, 1u32, 3u32), vec![e, 6u32, 1]);
    for start in 0u32..4 {
        p.returns("rest", (&data, start, start), Vec::<u32>::new(e));
    }
    for end in [4u32, u32::MAX] {
        p.rejects("rest", (&data, 1u32, end));
    }
}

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

#[test]
fn array_and_filtered_range_keep_order_and_the_first_snapshot() {
    let p = Pair::new("vectors");
    let e = p.env();
    for n in [0u32, 2, u32::MAX] {
        p.returns(
            "tickets",
            (n,),
            (vec![e, 1u32, 2, 3], vec![e, 1u32, 2, 3, n, n, 2, 0]),
        );
    }
}

#[test]
fn extending_from_an_sdk_vector_decodes_only_the_suffix() {
    let p = Pair::new("vectors");
    let e = p.env();
    let empty = Vec::<u32>::new(e);
    let ids = vec![e, 4u32, 4, u32::MAX, 0];
    p.returns(
        "merge",
        (ids.clone(), empty.clone()),
        (ids.clone(), empty.clone()),
    );
    p.returns(
        "merge",
        (vec![e, 3u32], ids.clone()),
        (vec![e, 3u32, 4, 4, u32::MAX, 0], ids),
    );
    p.rejects("merge", (empty.clone(), vec![e, 1u32, 2, 3, 4, 5]));

    // An append of raw handles would incorrectly accept this suffix.
    let mixed: Vec<Val> = vec![e, 5u32.into_val(e), false.into_val(e)];
    p.rejects("merge", (empty, mixed.clone()));
    let mut expected = mixed.clone();
    expected.push_back(9u32.into_val(e));
    p.returns("merge", (mixed, vec![e, 9u32]), (expected, vec![e, 9u32]));
}

#[test]
fn vector_from_iter_reverses_pages_without_reading_inside_each_page() {
    let p = Pair::new("vectors");
    let e = p.env();
    let empty = Vec::<Vec<u32>>::new(e);
    p.returns("newest", (empty.clone(),), empty);
    let first = vec![e, 1u32, 2];
    let middle = Vec::<u32>::new(e);
    let last = vec![e, 3u32];
    p.returns(
        "newest",
        (vec![e, first.clone(), middle.clone(), last.clone()],),
        vec![e, last, middle, first],
    );
    let pages = vec![e, vec![e, false]];
    p.returns("newest", (pages.clone(),), pages);
    p.rejects("newest", (vec![e, 3u32],));
    let page = Vec::<u32>::new(e);
    for bad in 0..3 {
        let mut batch = Vec::<Val>::new(e);
        for i in 0..3 {
            batch.push_back(if i == bad {
                false.into_val(e)
            } else {
                page.clone().into_val(e)
            });
        }
        p.rejects("newest", (batch,));
    }
    p.rejects(
        "newest",
        (vec![e, page.clone(), page.clone(), page.clone(), page],),
    );
}
