use crate::{diagnostic, model};

#[test]
fn raw_union_queries_preserve_evaluation_order_and_traps() {
    for (value, ok) in [
        ("Timepoint(TimePoint(2))", true),
        ("Duration(Duration(9))", true),
        ("U128(UInt128Parts { lo: 1, hi: 2 })", true),
        ("I128(Int128Parts { hi: -1, lo: 2 })", true),
        (
            "I256(Int256Parts { hi_lo: 0, hi_hi: -1, lo_hi: 0, lo_lo: 7 })",
            true,
        ),
        (
            "U256(UInt256Parts { lo_hi: 3, hi_hi: 2, hi_lo: 4, lo_lo: 1 })",
            true,
        ),
        ("LedgerKeyNonce(ScNonceKey { nonce: -4 })", false),
        ("Error(ScError::Contract(9))", true),
        ("Error(ScError::Value(ScErrorCode::InvalidInput))", true),
    ] {
        model(&format!("#[contract] pub fn f()->bool ensures {{ result == {ok} }} {{ Val::can_represent_scval_recursive(&ScVal::{value}) }}"));
    }
    model("#[contract] pub fn f(x:u64)->i32 traps_if { x == 0 } ensures { result == 9 } { ScVal::U128(UInt128Parts { lo: 1 / x, hi: x }).discriminant() as i32 }");
    model("#[contract] pub fn f() -> bool ensures { result } { ScVal::LedgerKeyContractInstance.validate().is_ok() }");
    model("#[contract] pub fn f() -> bool ensures { result } { ScVal::Map(None).validate().is_err() }");
}

#[test]
fn reflection_uses_the_pinned_types_without_adding_wire_variants() {
    model(
        r#"use soroban_sdk::xdr::{self, VERSION as V, XDR_FILES_SHA256 as FILES, r#const as limits};
    fn kinds<T: Union<ScErrorType> + Name>() -> u32 { T::variants().count() as u32 }
    fn codes<T: Enum + ReadXdr + WriteXdr + Copy + 'static>() -> u32 { T::variants().count() as u32 }
    #[contract] pub fn f()->u32 ensures { result == 20 } { kinds::<ScError>() + codes::<ScErrorCode>() }
    #[contract] pub fn check()->bool ensures { result } { V.features.is_empty() && !FILES.is_empty() && limits::MAX_SIGNERS == xdr::MAX_SIGNERS }
    #[contract] pub fn version()->String reads {} { V.rev }
    #[contract] pub fn label()->String reads {} { ScErrorType::Contract.name() }
    #[contract] pub fn label2()->String reads {} { ScErrorCode::InvalidAction.name() }"#,
    );
}

#[test]
fn xdr_diagnostics_keep_the_source_boundary() {
    for (source, message) in [
        (
            "ScVal::U128(7).validate().is_ok()",
            "expected UInt128Parts fields",
        ),
        (
            "ScVal::U128(Int128Parts{hi:0,lo:0}).validate().is_ok()",
            "complete UInt128Parts",
        ),
        (
            "ScVal::U128(UInt128Parts{hi:0,hi:0}).validate().is_ok()",
            "duplicate",
        ),
        (
            "ScVal::U128(UInt128Parts{lo:0}).validate().is_ok()",
            "missing",
        ),
        (
            "ScVal::Timepoint(1).validate().is_ok()",
            "expected TimePoint",
        ),
        (
            "ScVal::Timepoint(Duration(1)).validate().is_ok()",
            "expected TimePoint",
        ),
        (
            "ScVal::Timepoint(TimePoint()).validate().is_ok()",
            "expects 1",
        ),
        ("ScVal::Error(v).validate().is_ok()", "expected ScError"),
        (
            "ScVal::Error(ScError::Missing(0)).validate().is_ok()",
            "expected an ScError variant",
        ),
        (
            "ScVal::Error(ScError::Auth(ScErrorType::Value)).validate().is_ok()",
            "expected an ScErrorCode",
        ),
        (
            "ScVal::Error(ScError::Auth(ScErrorCode::No)).validate().is_ok()",
            "expected an ScErrorCode",
        ),
        (
            "ScVal::Map(Some(10)).validate().is_ok()",
            "missing XDR container",
        ),
        ("ScVal::Vec(None).validate(1).is_ok()", "expects 0"),
        ("Validate::validate().is_ok()", "expects 1"),
        ("ScVal::I32(-3).validate().is_ok(0)", "expects 0"),
        ("xdr::VERSION.bad", "expected VERSION"),
        ("xdr::XDR_FILES_SHA256[0].2", "expected an XDR file"),
        ("xdr::XDR_FILES_SHA256[99].0", "out of range"),
        ("xdr::int128_helpers::bad(0)", "unknown XDR integer"),
        ("xdr::int128_helpers::i128_hi(0, 1)", "expects 1"),
        ("xdr::int128_helpers::u128_from_pieces(0)", "expects 2"),
    ] {
        let error = diagnostic(&format!("#[contract] pub fn f()->bool {{ {source} }}"));
        assert!(error.contains(message), "{source}: {error}");
    }
    for generic in ["T:Enum", "T:Union<ScValType>", "T:Name"] {
        let error = diagnostic(&format!(
            "fn g<{generic}>() {{}} #[contract] pub fn f() {{ g::<u32>(); }}"
        ));
        assert!(error.contains("does not implement"), "{error}");
    }
}

#[test]
fn raw_variants_use_the_correct_discriminant_and_const_namespace() {
    model(
        r#"use soroban_sdk::xdr::{r#const::MAX_SIGNERS, ScErrorType,ScVal,ScValType,Variants};
        fn tagged<T:ReadXdr>(n:T)->T{n}
        #[contract]pub fn variants()->bool ensures {result}{
          let x: Option<u32> = Some(1);
          tagged(x).is_some() && MAX_SIGNERS == 20 &&
          <ScVal as Variants<ScValType>>::variants().count()==23 &&
          <ScError as Variants<ScErrorType>>::variants().len()==10 &&
          ScErrorType::Value as i32==8 && ScValType::U64 as u32==5
        }"#,
    );
    for code in [
        "ScVal::U256(UInt256Parts{hi_hi:0}).validate().is_ok()",
        "<ScVal as Variants<ScErrorType>>::variants().count()",
        "<ScVal as Clone>::clone().len()",
        "<(ScVal,) as Variants<ScValType>>::variants().count()",
        "<ScVal as Variants>::variants().count()",
        "u32::from::<u32>(1).len()",
        "array[1].0",
    ] {
        diagnostic(&format!("#[contract]pub fn f(){{{code};}}"));
    }
}

#[test]
fn xdr_variant_arrays_resolve_only_the_right_tag_and_static_index() {
    model(
        r#"
    #[contract] pub fn inspect() -> i32 ensures { result == 3 } {
        ScError::VARIANTS[3] as i32
    }
    #[contract] pub fn count() -> bool ensures { result } {
        ScErrorType::VARIANTS.len() == 10 && !ScErrorCode::VARIANTS_STR.is_empty()
    }
    #[contract] pub fn field() -> String reads {} { ScVal::VARIANTS_STR[3] }
    #[contract] pub fn label() -> String reads {} { ScValType::VARIANTS[4].name() }
    #[contract] pub fn tag() -> bool ensures { result } {
        let error = Error::from((ScErrorType::VARIANTS[3], ScErrorCode::VARIANTS[3]));
        error.is_type(ScErrorType::Storage) && error.is_code(ScErrorCode::MissingValue)
    }"#,
    );
    for body in [
        "ScError::VARIANTS[10] as i32",
        "ScVal::VARIANTS_STR[80] as i32",
    ] {
        assert!(diagnostic(&format!(
            "#[contract] pub fn f()->i32 reads {{}} {{ {body} }}"
        ))
        .contains("variant index out of range"));
    }
}

#[test]
fn xdr_errors_encode_once_and_require_the_correct_source() {
    model(
        r#"
    #[contract] pub fn owned(code:u32)->bool ensures { result } {
        let a: Val = From::from(ScError::Contract(code));
        let b = Val::from(&ScError::Contract(code));
        a.get_payload() == b.get_payload()
    }
    #[contract] pub fn rejected() -> bool ensures { result } {
        let err = Error::from(xdr::Error::Invalid);
        let erased: ConversionError = From::from(xdr::Error::LengthLimitExceeded);
        err.is_code(ScErrorCode::InvalidInput) && Error::from(erased).is_code(ScErrorCode::UnexpectedType)
    }
    #[contract] pub fn limits() -> bool ensures { result } {
        let err = Error::from(xdr::Error::DepthLimitExceeded);
        err.is_code(ScErrorCode::ExceededLimit) && err.is_type(ScErrorType::Context)
    }
    #[contract] pub fn eager(code:u32)->bool traps_if { code == 0 } ensures { result } {
        Error::from(ScError::Contract(1 / code)).is_type(ScErrorType::Contract)
    }"#,
    );
    for (src, expected) in [
        ("Error::from(&ScError::Contract(1))", "owned ScError"),
        ("Error::from(xdr::Error::Io)", "unsupported guest XDR error"),
        (
            "Val::from(ScError::Unknown(4))",
            "expected an ScError variant",
        ),
    ] {
        let message = diagnostic(&format!(
            "#[contract] pub fn f() reads {{}} {{ let _ = {src}; }}"
        ));
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn local_error_words_retain_their_category_across_a_choice_and_a_borrow() {
    model(
        r#"
    use soroban_sdk::xdr::{self, ScError, ScErrorCode, ScErrorType};
    #[contract] pub fn borrowed(n:u32) -> bool ensures { result } {
        let input: ScError = ScError::Contract(n);
        let a: Val = From::<&ScError>::from(&input);
        let b: Val = <Val as From<ScError>>::from(input);
        a.get_payload() == b.get_payload()
    }
    #[contract] pub fn category(limit: bool) -> bool ensures { result == limit } {
        let wire: xdr::Error = if limit { xdr::Error::LengthLimitExceeded } else { xdr::Error::LengthExceedsMax };
        let sdk: Error = wire.into();
        sdk.is_type(ScErrorType::Context)
    }
    #[contract] pub fn report(n:u32) -> bool ensures { result } {
        let wire: xdr::Error = xdr::Error::from(Error::from_contract_error(n));
        let out: Error = wire.into();
        out.is_code(ScErrorCode::InvalidInput)
    }
    #[contract] pub fn local(n:u32) -> u32 ensures { result == n } {
        let payload = ScError::Contract(n);
        Error::from_scerror(payload).get_code()
    }"#,
    );
    for (src, expected) in [
        (
            "let _ = <Val as From<ScError>>::from(&ScError::Contract(7));",
            "matching From",
        ),
        (
            "let _ = <Val as From<&ScError>>::from(ScError::Contract(7));",
            "matching From",
        ),
        (
            "let _ = Val::from(&&ScError::Contract(7));",
            "no From conversion",
        ),
        (
            "let _ = Error::from(&ScError::Contract(7));",
            "owned ScError",
        ),
    ] {
        let snippet = format!("#[contract] pub fn f() reads {{}} {{ {src} }}");
        let why = diagnostic(&snippet);
        assert!(why.contains(expected), "{src} => {why}");
    }
    let why = diagnostic("#[contract] pub fn f()->xdr::Error reads {} { xdr::Error::Unsupported }");
    assert!(why.contains("local XDR errors"), "{why}");
}
