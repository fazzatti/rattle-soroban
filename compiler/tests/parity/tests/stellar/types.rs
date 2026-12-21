//! Exercise the SDK's custom type examples with an independent wire oracle.
use super::{record_auth, Pair};
use soroban_sdk::{
    map, symbol_short, testutils::Address as _, vec, Address, Bytes, BytesN, Env, Error, IntoVal,
    Map, String, Symbol, Val, I256, U256,
};

fn record(e: &Env) -> Map<Symbol, Val> {
    map![
        e,
        (symbol_short!("c"), symbol_short!("world").into_val(e)),
        (symbol_short!("a"), 42u32.into_val(e)),
        (symbol_short!("b"), true.into_val(e))
    ]
}

#[test]
fn scalar_tags_and_signs_round_trip_at_their_limits() {
    let p = Pair::new("other_custom_types");
    p.returns("i32_", (i32::MIN,), i32::MIN);
    p.returns("u32_", (u32::MAX,), u32::MAX);
    p.returns("i64_", (i64::MIN,), i64::MIN);
    p.returns("i128", (i128::MAX,), i128::MAX);
    p.returns("u128", (u128::MAX,), u128::MAX);
    let max = U256::max_value(p.env());
    let min = I256::min_value(p.env());
    p.returns("u256", (&max,), &max);
    p.returns("i256", (&min,), &min);
}

#[test]
fn even_input_returns_the_named_error() {
    let p = Pair::new("other_custom_types");
    p.returns("u32_fail_on_even", (5u32,), 5u32);
    assert_eq!(
        p.compare("u32_fail_on_even", (4u32,)),
        Err(Error::from_contract_error(1))
    );
}

#[test]
fn an_authorized_address_is_both_a_topic_and_a_result() {
    let p = Pair::new("other_custom_types");
    let user = Address::generate(p.env());
    p.returns("addresse", (&user,), &user);
    p.rejects("auth", (&user, symbol_short!("signed")));
    record_auth(&p);
    p.returns("auth", (&user, symbol_short!("signed")), &user);
}

#[test]
fn void_and_value_defaults_return_the_void_tag() {
    let p = Pair::new("other_custom_types");
    p.returns("woid", (), ());
    p.returns("val", (), ());
}

#[test]
fn persistent_count_starts_at_zero_and_survives_the_next_call() {
    let p = Pair::new("other_custom_types");
    p.returns("get_count", (), 0u32);
    p.returns("inc", (), 1u32);
    p.returns("get_count", (), 1u32);
}

#[test]
fn symbol_and_string_remain_distinct_from_opaque_bytes() {
    let p = Pair::new("other_custom_types");
    let e = p.env();
    let tag = symbol_short!("world");
    let text = String::from_str(e, "world");
    let bytes = Bytes::from_slice(e, b"world\0\0");
    let fixed = BytesN::from_array(e, &[6u8; 9]);
    p.returns("hello", (&tag,), &tag);
    p.returns("string", (&text,), &text);
    p.returns("bytes", (&bytes,), &bytes);
    p.returns("bytes_n", (&fixed,), &fixed);
}

#[test]
fn booleans_control_the_result_of_a_multi_argument_method() {
    let p = Pair::new("other_custom_types");
    p.returns("boolean", (true,), true);
    p.returns("not", (false,), true);
    p.returns("multi_args", (8u32, true), 8u32);
}

#[test]
fn container_elements_keep_their_types_and_order() {
    let p = Pair::new("other_custom_types");
    let e = p.env();
    let entries = map![e, (3u32, false), (8u32, true)];
    let xs = vec![e, 2u32, 1, 3];
    let pair = (symbol_short!("pair"), 9u32);
    p.returns("map", (&entries,), &entries);
    p.returns("vec", (&xs,), &xs);
    p.returns("tuple", (&pair,), &pair);
    p.returns("option", (Some(0u32),), Some(0u32));
    p.returns("option", (None::<u32>,), None::<u32>);
}

#[test]
fn tuple_structs_contain_a_record_and_a_tagged_enum() {
    let p = Pair::new("other_custom_types");
    let e = p.env();
    let row = record(e);
    let simple = vec![e, symbol_short!("Third")];
    p.returns("strukt", (&row,), &row);
    p.returns(
        "strukt_hel",
        (&row,),
        vec![e, symbol_short!("Hello"), symbol_short!("world")],
    );
    p.returns("simple", (&simple,), &simple);
    let wrapped = (row, simple);
    p.returns("tuple_strukt", (&wrapped,), &wrapped);
}

#[test]
fn numeric_discriminants_and_multi_field_variants_use_separate_encodings() {
    let p = Pair::new("other_custom_types");
    p.returns("card", (12u32,), 12u32);
    p.rejects("card", (10u32,));
    let asset = (
        symbol_short!("Asset"),
        Address::generate(p.env()),
        i128::MIN,
    );
    p.returns("complex", (&asset,), &asset);
}

#[test]
fn a_record_can_contain_nested_variants_and_vectors() {
    let p = Pair::new("other_custom_types");
    let e = p.env();
    let admin = Address::generate(e);
    let asset = (symbol_short!("Stellar"), admin.clone());
    let variant = (symbol_short!("Some"), (admin.clone(), 900i128));
    let mut row: Map<Symbol, Val> = Map::new(e);
    row.set(symbol_short!("admin"), admin.into_val(e));
    row.set(symbol_short!("a64"), 1u64.into_val(e));
    row.set(
        Symbol::new(e, "assets_vec"),
        vec![e, asset.clone()].into_val(e),
    );
    row.set(Symbol::new(e, "base_asset"), asset.into_val(e));
    row.set(symbol_short!("a32"), 2u32.into_val(e));
    row.set(symbol_short!("b32"), 3u32.into_val(e));
    row.set(symbol_short!("c32"), 4u32.into_val(e));
    row.set(Symbol::new(e, "complex_enum3"), variant.into_val(e));
    p.returns("complex_struct", (&row,), &row);
}
