//! SDK 30 decodes named records by field name. Old and forward-compatible
//! shapes are normalized only when the guest actually decodes a record.
use super::Pair;
use soroban_sdk::{map, symbol_short, vec, Env, IntoVal, Map, Symbol, Val, Vec};

fn legacy(e: &Env, amount: u32) -> Map<Symbol, Val> {
    map![e, (symbol_short!("amount"), amount.into_val(e))]
}

fn current(e: &Env, amount: u32) -> Map<Symbol, Val> {
    let mut row = legacy(e, amount);
    row.set(symbol_short!("note"), ().into_val(e));
    row
}

#[test]
fn a_missing_optional_field_is_returned_as_explicit_void() {
    let p = Pair::new("records");
    let e = p.env();
    p.returns("echo", (legacy(e, 17),), current(e, 17));
}

#[test]
fn an_unknown_field_is_dropped_even_if_it_sorts_before_the_known_fields() {
    let p = Pair::new("records");
    let e = p.env();
    let mut future = current(e, 29);
    future.set(symbol_short!("added"), true.into_val(e));
    future.set(symbol_short!("vendor"), 8u64.into_val(e));
    p.returns("echo", (future,), current(e, 29));
}

#[test]
fn a_missing_required_field_rejects_at_the_abi_boundary() {
    let p = Pair::new("records");
    p.rejects("echo", (Map::<Symbol, Val>::new(p.env()),));
}

#[test]
fn an_unknown_field_cannot_replace_a_required_field() {
    let p = Pair::new("records");
    let e = p.env();
    let mut wrong = Map::<Symbol, Val>::new(e);
    wrong.set(symbol_short!("note"), ().into_val(e));
    wrong.set(symbol_short!("units"), 7u32.into_val(e));
    p.rejects("echo", (wrong,));
}

#[test]
fn an_omitted_label_can_be_accessed_as_none() {
    let p = Pair::new("records");
    p.returns("label", (legacy(p.env(), 0),), None::<Symbol>);
}

#[test]
fn explicit_optional_values_remain_present() {
    let p = Pair::new("records");
    let e = p.env();
    let mut row = current(e, 100);
    let label = Symbol::new(e, "a_longer_label");
    row.set(symbol_short!("note"), label.clone().into_val(e));
    p.returns("label", (row,), Some(label));
}

#[test]
fn two_nested_records_are_converted_independently() {
    let p = Pair::new("records");
    let e = p.env();
    let input = map![
        e,
        (symbol_short!("from"), legacy(e, 4)),
        (symbol_short!("to"), legacy(e, 9))
    ];
    let expected = map![
        e,
        (symbol_short!("from"), current(e, 4)),
        (symbol_short!("to"), current(e, 9))
    ];
    p.returns("transfer", (input,), expected);
}

#[test]
fn tuples_decode_each_record_without_changing_other_elements() {
    let p = Pair::new("records");
    let e = p.env();
    p.returns("tuple", ((legacy(e, 18), 6u32),), (current(e, 18), 6u32));
}

#[test]
fn tagged_variants_normalize_their_payloads() {
    let p = Pair::new("records");
    let e = p.env();
    let tag = symbol_short!("Submitted");
    p.returns(
        "operation",
        ((tag.clone(), legacy(e, 11)),),
        (tag, current(e, 11)),
    );
}

#[test]
fn missing_required_values_are_recoverable_in_a_lazy_collection() {
    let p = Pair::new("records");
    let e = p.env();
    p.returns("first", (vec![e, Map::<Symbol, Val>::new(e)],), None::<Val>);
}

#[test]
fn a_fallible_read_materializes_the_typed_record() {
    let p = Pair::new("records");
    let e = p.env();
    p.returns("first", (vec![e, legacy(e, 91)],), current(e, 91));
}

#[test]
fn forwarding_a_vector_preserves_uninspected_raw_entries() {
    let p = Pair::new("records");
    let e = p.env();
    let rows = vec![e, legacy(e, 91), Map::<Symbol, Val>::new(e)];
    p.returns("list", (rows.clone(),), rows);
}

#[test]
fn an_empty_variant_vector_rejects_on_input() {
    let p = Pair::new("records");
    p.rejects("operation", (Vec::<Val>::new(p.env()),));
}

#[test]
fn a_non_symbol_key_aborts_even_a_fallible_struct_decode() {
    let p = Pair::new("records");
    let e = p.env();
    let wrong = map![e, (4u32, 3u32)];
    p.rejects("first", (vec![e, wrong],));
}

#[test]
fn replacing_a_nested_field_keeps_the_side_effect_on_its_sibling() {
    let p = Pair::new("records");
    let e = p.env();
    let mut input = current(e, 73);
    let mut output = current(e, 74);
    input.set(symbol_short!("note"), symbol_short!("paid").into_val(e));
    output.set(symbol_short!("note"), symbol_short!("paid").into_val(e));
    p.returns("change", ((input, 3u32), false), (output, 73u32));
}

#[test]
fn a_reset_in_the_right_operand_happens_before_checked_addition() {
    let p = Pair::new("records");
    let e = p.env();
    p.returns(
        "change",
        ((legacy(e, u32::MAX), 2u32), true),
        (current(e, 1), u32::MAX),
    );
}

#[test]
fn updating_the_same_nested_field_without_reset_traps_on_overflow() {
    let p = Pair::new("records");
    p.rejects("change", ((current(p.env(), u32::MAX), 2u32), false));
}

#[test]
fn wrong_tuple_length_is_reported_before_the_first_field_is_decoded() {
    use soroban_sdk::xdr::{ScErrorCode, ScErrorType, ScVal};
    let p = Pair::new("records");
    // The one item also has the wrong type. Rust unpacks the vector first.
    let simulation = p.rattle.simulate(
        &p.rattle.address,
        "tuple",
        &[ScVal::Vec(Some(soroban_sdk::xdr::ScVec(
            std::vec![ScVal::U32(1)].try_into().unwrap(),
        )))],
        None,
    );
    assert_eq!(
        simulation.result,
        Err((ScErrorType::Object, ScErrorCode::UnexpectedSize).into())
    );
    p.rejects("tuple", ((1u32,),));
}

#[test]
fn a_valid_tuple_prefix_does_not_allow_extra_fields() {
    let p = Pair::new("records");
    p.rejects("tuple", ((current(p.env(), 18), 6u32, 9u32),));
}

#[test]
fn a_reservation_is_visible_through_the_enum_tuple_and_sdk_vector() {
    let p = Pair::new("records");
    let e = p.env();
    let key = |tag: Symbol, row: Map<Symbol, Val>| -> Vec<Val> {
        vec![e, tag.into_val(e), row.into_val(e)]
    };
    let tag = symbol_short!("Submitted");
    let hit = key(tag.clone(), current(e, 71));
    p.returns("by_parts", (&hit,), None::<u32>);
    p.returns("reserve", (legacy(e, 71), 31u32), 31u32);
    p.returns("by_parts", (&hit,), Some(31u32));
    p.returns("reserve", (current(e, 71), 0u32), 0u32);
    p.returns("by_parts", (&hit,), Some(0u32));
    for miss in [
        key(tag.clone(), legacy(e, 71)),
        key(tag, current(e, 72)),
        key(symbol_short!("submitted"), current(e, 71)),
        Vec::new(e),
    ] {
        p.returns("by_parts", (miss,), None::<u32>);
    }
}

#[test]
fn a_record_key_includes_the_explicit_void_but_a_raw_map_keeps_its_shape() {
    let p = Pair::new("records");
    let e = p.env();
    p.returns("index", (legacy(e, 9), false), ());
    p.returns("by_fields", (current(e, 9),), Some(false));
    p.returns("by_fields", (legacy(e, 9),), None::<bool>);
    p.returns("index", (current(e, 9), true), ());
    p.returns("by_fields", (current(e, 9),), Some(true));
    p.returns("by_fields", (current(e, 10),), None::<bool>);
}

#[test]
fn a_raw_u32_overwrites_a_typed_key_but_other_tags_do_not() {
    let p = Pair::new("records");
    let e = p.env();
    let cases: [(Val, u32); 7] = [
        (41u32.into_val(e), 93u32),
        (42u32.into_val(e), 1),
        (41i32.into_val(e), 1),
        (41u64.into_val(e), 1),
        (symbol_short!("N").into_val(e), 1),
        ((41u32,).into_val(e), 1),
        (current(e, 41).into_val(e), 1),
    ];
    for (raw, expected) in cases {
        p.returns("replace", (41u32, raw, 93u32), expected);
    }
}

#[test]
fn a_string_and_the_same_bytes_are_independent_temporary_entries() {
    let p = Pair::new("records");
    for code in [*b"Code", *b"ABCD", [0u8; 4], [255u8; 4]] {
        let arg = soroban_sdk::BytesN::from_array(p.env(), &code);
        p.returns("label_keys", (arg, 89u32), (89u32, 7u32));
    }
}
