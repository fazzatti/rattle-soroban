use super::*;

#[test]
fn callable_trait_paths_are_not_serializable_contract_types() {
    let bound: syn::TraitBound = syn::parse_quote!(Fn(u32) -> u32);
    let input = syn::Type::Path(syn::TypePath {
        qself: None,
        path: bound.path,
    });
    assert!(Names::default()
        .parse(&input)
        .unwrap_err()
        .contains("unsupported Soroban type"));
}

#[test]
fn signed_host_words_keep_their_sign_when_a_val_tag_is_specified() {
    assert_eq!(super::super::host::ty("I32Val"), Ty::I32);
}

#[test]
#[should_panic(expected = "local result in public interface")]
fn internal_conversion_pairs_have_no_wire_type() {
    // No SDK syntax names this internal type. Fail closed if the backend
    // is handed an invalid public type by a future compiler pass.
    Ty::LocalResult(Box::new(Ty::U32), Box::new(Ty::Void)).xdr();
}

// Check the public type encoding separately from the surface parser and the
// generated client. A spelling round trip could miss two swapped XDR tags.
#[test]
fn signed_and_unsigned_integer_widths_have_distinct_sdk_tags() {
    assert_eq!(Ty::I32.xdr(), D::I32);
    assert_eq!(Ty::I64.xdr(), D::I64);
    assert_eq!(Ty::I128.xdr(), D::I128);
    assert_eq!(Ty::I256.xdr(), D::I256);
    assert_eq!(Ty::U32.xdr(), D::U32);
    assert_eq!(Ty::U64.xdr(), D::U64);
    assert_eq!(Ty::U128.xdr(), D::U128);
    assert_eq!(Ty::U256.xdr(), D::U256);
}

#[test]
fn address_time_and_text_values_have_independent_sdk_tags() {
    assert_eq!(Ty::Address.xdr(), D::Address);
    assert_eq!(Ty::MuxedAddress.xdr(), D::MuxedAddress);
    assert_eq!(Ty::Timepoint.xdr(), D::Timepoint);
    assert_eq!(Ty::Duration.xdr(), D::Duration);
    assert_eq!(Ty::String.xdr(), D::String);
    assert_eq!(Ty::Symbol.xdr(), D::Symbol);
    assert_eq!(Ty::Bytes.xdr(), D::Bytes);
    assert_eq!(Ty::BytesN(8).xdr(), D::BytesN(x::ScSpecTypeBytesN { n: 8 }));
}

#[test]
fn empty_raw_status_and_boolean_results_remain_distinguishable() {
    assert_eq!(Ty::Void.xdr(), D::Void);
    assert_eq!(Ty::Val.xdr(), D::Val);
    assert_eq!(Ty::Bool.xdr(), D::Bool);
    assert_eq!(Ty::Error.xdr(), D::Error);
}

#[test]
fn nested_contract_results_keep_keys_elements_and_error_type_in_order() {
    let ty = Names::default()
        .parse(&syn::parse_quote!(
            Result<(Map<Address, Vec<i128>>, Option<u64>), AssetError>
        ))
        .unwrap();
    let D::Result(result) = ty.xdr() else {
        panic!("missing result tag")
    };
    let D::Udt(error) = *result.error_type else {
        panic!("missing contract error")
    };
    assert_eq!(error.name.as_slice(), b"AssetError");
    let D::Tuple(fields) = *result.ok_type else {
        panic!("missing result tuple")
    };
    let [D::Map(entries), D::Option(secondary)] = fields.value_types.as_slice() else {
        panic!("fields out of order")
    };
    assert_eq!(*entries.key_type, D::Address);
    let D::Vec(items) = &*entries.value_type else {
        panic!("missing value list")
    };
    assert_eq!(*items.element_type, D::I128);
    assert_eq!(*secondary.value_type, D::U64);
}

#[test]
#[should_panic(expected = "local result in public interface")]
fn an_invocation_failure_cannot_appear_in_a_wire_type() {
    Ty::InvokeError.xdr();
}

#[test]
fn a_bls_g2_argument_has_the_sdk_fixed_width_in_the_interface() {
    assert_eq!(
        Ty::Curve(Wrapper::Bls12381G2Affine).xdr(),
        D::BytesN(x::ScSpecTypeBytesN { n: 192 })
    );
}
