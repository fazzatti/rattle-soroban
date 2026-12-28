use super::Pair;
use soroban_sdk::{map, vec, Bytes, BytesN, IntoVal, Symbol, Val, Vec};

#[test]
fn macro_bytes_preserve_leading_zeros_and_partial_bytes() {
    let p = Pair::new("literals");
    let e = p.env();
    p.returns(
        "buffers",
        (),
        (
            Bytes::new(e),
            Bytes::from_slice(e, &[1, 15]),
            Bytes::from_slice(e, &[0, 3, 255]),
            BytesN::<3>::from_array(e, &[0, 0, 171]),
            BytesN::<2>::from_array(e, &[3, 4]),
        ),
    );
}

#[test]
fn a_byte_literal_is_not_limited_to_machine_integers() {
    let p = Pair::new("literals");
    p.returns(
        "generated",
        (),
        BytesN::<32>::from_array(
            p.env(),
            &[
                0, 17, 34, 51, 68, 85, 102, 119, 136, 153, 170, 187, 204, 221, 238, 255, 1, 35, 69,
                103, 137, 171, 205, 239, 1, 35, 69, 103, 137, 171, 205, 239,
            ],
        ),
    );
}

#[test]
fn temporary_pop_returns_the_last_element_without_modifying_the_original() {
    let p = Pair::new("literals");
    let v = vec![p.env(), 1u32, 2u32];
    p.returns("temporary", (&v,), (Some(2u32), v.clone()));
    let empty = Vec::<u32>::new(p.env());
    p.returns("temporary", (&empty,), (None::<u32>, empty.clone()));
}

#[test]
fn a_struct_probe_checks_the_field_name_and_the_value() {
    let p = Pair::new("literals");
    let e = p.env();
    p.returns(
        "record",
        (vec![e, map![e, (Symbol::new(e, "price"), 1u32)]],),
        true,
    );
    p.returns(
        "record",
        (vec![e, map![e, (Symbol::new(e, "units"), 1u32)]],),
        false,
    );
    p.returns(
        "record",
        (vec![e, map![e, (Symbol::new(e, "price"), false)]],),
        false,
    );
}

#[test]
fn union_probes_check_discriminants_arity_and_nested_fields() {
    let p = Pair::new("literals");
    let e = p.env();
    let active: Vec<Val> = vec![
        e,
        Symbol::new(e, "Active").into_val(e),
        map![e, (Symbol::new(e, "price"), 8u32)].into_val(e),
    ];
    let wrong: Vec<Val> = vec![
        e,
        Symbol::new(e, "Active").into_val(e),
        map![e, (Symbol::new(e, "price"), false)].into_val(e),
    ];
    p.returns("offer", (vec![e, active],), true);
    p.returns("offer", (vec![e, wrong],), false);
    p.returns("offer", (vec![e, Vec::<Val>::new(e)],), false);
    p.returns(
        "offer",
        (vec![e, vec![e, Symbol::new(e, "Active")]],),
        false,
    );
    p.returns("offer", (vec![e, vec![e, 5u32]],), false);
    p.returns("offer", (vec![e, vec![e, Symbol::new(e, "None")]],), true);
}

#[test]
fn an_unknown_variant_name_aborts_even_inside_try_get() {
    let p = Pair::new("literals");
    let e = p.env();
    p.rejects("offer", (vec![e, vec![e, Symbol::new(e, "Missing")]],));
}

#[test]
fn short_variants_decode_available_fields_before_reporting_missing_ones() {
    use soroban_sdk::{
        xdr::{ScErrorCode, ScErrorType, ScVal},
        TryFromVal,
    };
    let p = Pair::new("literals");
    let e = p.env();
    let update = |name: &str| -> Vec<Val> {
        let offer = vec![e, Symbol::new(e, name)];
        vec![e, Symbol::new(e, "Set").into_val(e), offer.into_val(e)]
    };
    let mut valid = update("None");
    p.returns("update_valid", (valid.clone(),), false);
    valid.push_back(9u32.into_val(e));
    p.returns("update_valid", (valid,), true);

    // Surplus fields fail before the macro inspects the nested discriminant.
    let mut extra = update("Missing");
    extra.push_back(9u32.into_val(e));
    extra.push_back(10u32.into_val(e));
    p.returns("update_valid", (extra,), false);

    // With one field missing the SDK still decodes the prefix. Its symbol
    // lookup fails in the host before the absent number can be observed.
    let short = update("Missing");
    let args = [ScVal::try_from_val(e, &short.to_val()).unwrap()];
    for guest in [&p.rust, &p.rattle] {
        let tx = guest.simulate(&guest.address, "update_valid", &args, None);
        assert_eq!(
            tx.result,
            Err((ScErrorType::Value, ScErrorCode::MissingValue).into())
        );
    }
    assert_eq!(
        p.compare("update_valid", (short,)),
        Err((ScErrorType::Context, ScErrorCode::InvalidAction).into())
    );
}

#[test]
fn qualified_traits_reencode_nested_records_and_reject_wrong_payloads() {
    let p = Pair::new("literals");
    let e = p.env();
    let update = |row| (Symbol::new(e, "Set"), (Symbol::new(e, "Active"), row), 9u32);
    let price = Symbol::new(e, "price");
    let raw = map![e, (Symbol::new(e, "extra"), 1u32), (price.clone(), 7u32)];
    let canonical = map![e, (price, 7u32)];
    p.returns("qualified", (update(raw),), update(canonical));
    p.returns("qualified", (1u32,), None::<Val>);
    p.returns(
        "qualified",
        ((Symbol::new(e, "Set"), (Symbol::new(e, "None"),)),),
        None::<Val>,
    );
    p.rejects(
        "qualified",
        ((Symbol::new(e, "Set"), (Symbol::new(e, "Unknown"),), 9u32),),
    );
}

#[test]
fn independent_unconstrained_storage_literals_keep_their_signed_tags() {
    let p = Pair::new("literals");
    p.returns("defaults", (), ());
    p.returns("active", (), 1i32);
}

#[test]
fn a_missing_entry_uses_the_signed_result_type_of_the_method() {
    Pair::new("literals").returns("active", (), 0i32);
}

#[test]
fn an_ignored_environment_and_default_val_return_wire_void() {
    Pair::new("literals").returns("empty", (), ());
}
