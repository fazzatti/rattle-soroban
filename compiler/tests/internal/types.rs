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

#[test]
#[should_panic(expected = "narrow Rust integer in contract spec")]
fn even_an_internal_narrow_value_must_not_be_given_a_public_wire_type() {
    // A malformed IR must never silently widen the published signature.
    Ty::I16.xdr();
}

#[test]
#[should_panic(expected = "local array in contract spec")]
fn malformed_ir_cannot_publish_fixed_arrays() {
    Ty::Array(Box::new(Ty::I32), 3).xdr();
}

#[test]
fn local_array_objects_have_their_backing_collection_tags() {
    assert_eq!(Ty::Array(Box::new(Ty::U8), 3).tag(), Ty::BytesN(3).tag());
    assert_eq!(
        Ty::Array(Box::new(Ty::I64), 2).tag(),
        Ty::Vec(Box::new(Ty::I64)).tag()
    );
}

#[test]
fn unicode_and_address_views_keep_private_tags_and_no_abi() {
    for ty in [
        Ty::Utf8Chunk(8),
        Ty::Text(4),
        Ty::Char,
        Ty::Surrogate,
        Ty::AddressPayload,
        Ty::ScError,
        Ty::CodecError,
    ] {
        ty.require_abi_width().unwrap_err();
        assert!(std::panic::catch_unwind(|| ty.xdr()).is_err());
    }
    assert_eq!(
        Ty::Utf8Chunk(8).tag(),
        Ty::Tuple(vec![Ty::Bytes, Ty::Bytes]).tag()
    );
    assert_eq!(Ty::Text(4).tag(), Ty::Bytes.tag());
    assert_eq!(Ty::Char.tag(), Ty::U32.tag());
}

#[test]
fn private_owners_round_trip_only_through_rust_source() {
    let names = Names::default();
    for ty in [
        Ty::HeapVec(Box::new(Ty::U32)),
        Ty::HeapDeque(Box::new(Ty::U32)),
        Ty::HeapList(Box::new(Ty::U32)),
        Ty::BinaryHeap(Box::new(Ty::U32)),
        Ty::OwnedText,
        Ty::HeapMap(Box::new(Ty::U32), Box::new(Ty::Bool)),
        Ty::HeapSet(Box::new(Ty::I64)),
        Ty::Boxed(Box::new(Ty::U32)),
        Ty::Pinned(Box::new(Ty::U32)),
        Ty::NonZero(Box::new(Ty::U32)),
        Ty::Wrapping(Box::new(Ty::U64)),
        Ty::Saturating(Box::new(Ty::I32)),
    ] {
        let spelling = analysis::spelling(&ty);
        let syntax = syn::parse_str(&spelling).unwrap();
        assert_eq!(names.parse(&syntax).unwrap(), ty, "{spelling}");
        ty.general_value().unwrap();
        ty.require_abi_width().unwrap_err();
        assert!(std::panic::catch_unwind(|| ty.xdr()).is_err(), "{spelling}");
    }
    let local = Ty::LocalResult(Box::new(Ty::U32), Box::new(Ty::Void));
    Ty::Boxed(Box::new(local.clone()))
        .general_value()
        .unwrap_err();
    Ty::HeapSet(Box::new(local)).general_value().unwrap_err();
}

#[test]
fn type_erasure_retains_the_concrete_witness_and_never_exports_a_wire_type() {
    let p = build("#![dialect(Rust)] #![soroban] #[contract]pub fn run(){}").unwrap();
    let word = Ty::AnyBox(Box::new(Ty::U32), true);
    let fixed = Ty::AnyBox(Box::new(Ty::U32), false);
    assert_ne!(word, fixed);
    for ty in [word, fixed] {
        ty.valid(&p.defs).unwrap();
        ty.general_value().unwrap();
        assert_eq!(ty.tag(), Ty::U32.tag());
        assert_eq!(
            analysis::spelling(&ty),
            "alloc::boxed::Box<dyn core::any::Any>"
        );
        assert!(ty.require_abi_width().unwrap_err().contains("dyn Any"));
        assert!(std::panic::catch_unwind(|| ty.xdr()).is_err());
    }
    Ty::AnyBox(Box::new(Ty::Named("Missing".into())), false)
        .valid(&p.defs)
        .unwrap_err();
}

#[test]
fn type_erasure_keeps_optional_and_fallible_values_local() {
    let p = build("#![dialect(Rust)] #![soroban] #[contract]pub fn run(){}").unwrap();
    let erased = Ty::AnyBox(Box::new(Ty::U32), true);
    let boxed = Ty::Boxed(Box::new(Ty::U32));
    let recovery = boxed.clone().outcome(Some(&erased), &p.defs);
    assert_eq!(
        recovery,
        Ty::LocalResult(Box::new(boxed), Box::new(erased.clone()))
    );
    recovery.valid(&p.defs).unwrap();
    assert_eq!(
        analysis::spelling(&recovery),
        "Result<alloc::boxed::Box<u32>, alloc::boxed::Box<dyn core::any::Any>>"
    );
    assert_eq!(
        erased.clone().outcome(Some(&Ty::Error), &p.defs),
        Ty::LocalResult(Box::new(erased.clone()), Box::new(Ty::Error))
    );
    assert_eq!(erased.clone().optional(), Ty::LocalOption(Box::new(erased)));
    assert!(recovery.general_value().is_err());
}

#[test]
fn generic_enum_tags_follow_the_declared_layout_through_private_boxes() {
    let program = build(
        "#![dialect(Rust)] #![soroban] enum Code<const N:usize>{Ready,Waiting} enum Packet<T>{Empty,Data(T)} #[contract]pub fn run(){}"
    ).unwrap();
    let names = &program.defs.names;
    let code = names.parse(&syn::parse_quote!(Code<4>)).unwrap();
    let packet = names.parse(&syn::parse_quote!(Packet<u32>)).unwrap();
    assert_eq!(code.tag(), Ty::U32.tag());
    assert_eq!(packet.tag(), Ty::Vec(Box::new(Ty::U32)).tag());
    for ty in [code, packet] {
        assert_eq!(Ty::Boxed(Box::new(ty.clone())).tag(), ty.tag());
        ty.require_abi_width().unwrap_err();
    }
}

#[test]
fn a_nested_public_signature_round_trips_and_checks_each_component() {
    let program = build(
        "#![dialect(Rust)] #![soroban] #[contracttype] pub struct Bid { pub price:u32 } #[contract]pub fn run(){}",
    ).unwrap();
    let defs = &program.defs;
    for src in [
        "()",
        "(u32,)",
        "Result<(Map<Address, Vec<Bid>>, Option<BytesN<32>>, bool), Error>",
        "Bls12381G2Affine",
    ] {
        let ty = defs.names.parse(&syn::parse_str(src).unwrap()).unwrap();
        ty.valid(defs).unwrap();
        ty.require_abi_width().unwrap();
        let written = analysis::spelling(&ty);
        let parsed = defs
            .names
            .parse(&syn::parse_str(&written).unwrap())
            .unwrap();
        assert_eq!(ty, parsed, "{written}");
        assert_eq!(ty.xdr(), parsed.xdr());
    }
    for bad in [
        Ty::Result(Box::new(Ty::U32), Box::new(Ty::Bool)),
        Ty::Option(Box::new(Ty::Void)),
        Ty::Map(Box::new(Ty::Address), Box::new(Ty::Named("Unknown".into()))),
    ] {
        bad.valid(defs).unwrap_err();
    }
}

#[test]
fn a_local_type_inside_a_container_cannot_leak_into_the_spec() {
    let p = build(
        "#![dialect(Rust)] #![soroban] struct Row<T> { price:T } enum Quote<T> { Empty, Bid(T) } #[contract]pub fn run(){}",
    ).unwrap();
    let defs = &p.defs;
    for ty in [
        defs.names.parse(&syn::parse_quote!(Row<u32>)).unwrap(),
        defs.names.parse(&syn::parse_quote!(Quote<u64>)).unwrap(),
        Ty::LocalRecord("Bid".into()),
        Ty::LocalEnum("Status".into()),
        Ty::Array(Box::new(Ty::U8), 2),
        Ty::HeapMap(Box::new(Ty::U32), Box::new(Ty::Bool)),
        Ty::HeapSet(Box::new(Ty::U32)),
        Ty::LocalOption(Box::new(Ty::Void)),
        Ty::LocalResult(Box::new(Ty::U32), Box::new(Ty::OpaqueError)),
        Ty::LocalResult(Box::new(Ty::NonZero(Box::new(Ty::U32))), Box::new(Ty::Void)),
        Ty::FromUtf8Error,
        Ty::ConversionError(ConversionKind::TryFromIntError),
        Ty::IntErrorKind,
        Ty::SolBytes32,
        Ty::DisjointError,
        Ty::Ordering,
        Ty::I16,
    ] {
        ty.valid(defs).unwrap();
        let diagnostic = ty.require_abi_width().unwrap_err();
        let ty = Ty::Vec(Box::new(Ty::Tuple(vec![Ty::Address, ty])));
        assert_eq!(
            ty.require_abi_width().unwrap_err(),
            diagnostic,
            "{}",
            analysis::spelling(&ty)
        );
    }
}

#[test]
fn erased_storage_and_local_buffers_cannot_cross_the_wire() {
    for (ty, message) in [
        (Ty::Char, "char is local"),
        (Ty::AnyBox(Box::new(Ty::U32), false), "Box<dyn Any>"),
        (Ty::BytesBuffer(16), "BytesBuffer is local"),
    ] {
        let why = ty.wire_safe().unwrap_err();
        assert!(why.contains(message), "{why}");
    }
}

#[test]
fn copy_based_xdr_conversion_needs_a_complete_record_layout() {
    // Even a source-checked Copy marker must not make an absent or
    // misclassified nested layout look like a fieldless Copy struct.
    let mut p = crate::soroban::build(
        r#"
        #![no_std]
        use soroban_sdk::{contract, contractimpl, Env, Bytes, xdr::ToXdr};
        #[derive(Clone, Copy)] struct Part(u32);
        #[derive(Clone, Copy)] struct Packet(Part);
        impl ToXdr for Packet { fn to_xdr(self, e:&Env)->Bytes { Bytes::new(e) } }
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn serialize(e:Env, n:u32)->Bytes { (&Packet(Part(n))).to_xdr(&e) }
        }
    "#,
    )
    .unwrap();
    p.defs.validate_sdk_extensions().unwrap();
    let layout = p.defs.types.remove("Part").unwrap();
    let check = |defs: &Defs| {
        let error = defs.validate_sdk_extensions().unwrap_err();
        assert!(
            error.contains("missing record layout for Copy ToXdr type Part"),
            "{error}"
        );
    };
    check(&p.defs);
    p.defs
        .types
        .insert("Part".into(), Data::Enum(Default::default(), false));
    check(&p.defs);
    p.defs.types.insert("Part".into(), layout);
    p.defs.validate_sdk_extensions().unwrap();
}

#[test]
fn copy_codec_walks_each_distinct_record_and_every_variant_before_accepting_the_receiver() {
    let src = r#"#![no_std]
        use core::num::{Wrapping, Saturating, NonZeroU32};
        use soroban_sdk::{contract, contractimpl, Env, Error, Bytes, xdr::ToXdr};
        #[derive(Clone, Copy)] struct Part(u32);
        #[derive(Clone, Copy)] enum Packet {
            Empty,
            Parts(Part, Part, [u8; 2], (bool, Option<u32>), Result<u32, Error>),
            Counters(Wrapping<u32>, Saturating<u32>, NonZeroU32),
        }
        impl ToXdr for Packet { fn to_xdr(self, e:&Env)->Bytes { Bytes::new(e) } }
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn encode(e:Env)->Bytes { (&Packet::Empty).to_xdr(&e) }
        }"#;
    let p = crate::soroban::build(src).unwrap();
    p.defs.validate_sdk_extensions().unwrap();

    // The executable uses only Empty. Changing a different variant must
    // still invalidate the Copy promise for the whole receiver.
    for (replacement, diagnostic) in [
        ("Bytes", "Copy ToXdr receiver"),
        ("Option<alloc::boxed::Box<u32>>", "Copy ToXdr receiver"),
        ("alloc::boxed::Box<Packet>", "Copy excludes heap fields"),
    ] {
        let invalid = src
            .replace("use core::num", "extern crate alloc; use core::num")
            .replace("Counters(Wrapping<u32>", &format!("Counters({replacement}"));
        let err = crate::soroban::build(&invalid).err().unwrap();
        assert!(err.contains(diagnostic), "{replacement} produced {err}");
    }
}
