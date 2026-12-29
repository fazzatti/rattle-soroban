//! The marker carries no rejected Val, even if a lazy collection keeps
//! that word alongside the conversion flag until the selected arm runs.
use crate::{error, model, rejected};

#[test]
fn sdk_conversion_marker_preserves_checked_read_status_and_evaluation_order() {
    let body = r#"
        use soroban_sdk::xdr::{ScErrorCode, ScErrorType};
        #[contractimpl] impl Test {
            pub fn inspect(e: Env) -> (bool, bool, u32, u32)
                reads {} ensures { result == (true, true, 7u32, 1u32) }
            {
                let raw = Vec::from_array(&e, [Val::TRUE.to_val(), Val::from_u32(7).to_val()]);
                let items = Vec::<u32>::from_val(&e, &&raw);
                let mut probes = 0u32;
                let bad: Result<Option<u32>, ConversionError> =
                    items.try_get({ probes += 1; 0 });
                let category = match bad {
                    Err(marker) => Error::from(marker).is_type(ScErrorType::Value),
                    Ok(_) => false,
                };
                let marker: ConversionError = items.try_first().unwrap_err();
                let code = Error::from(marker).is_code(ScErrorCode::UnexpectedType);
                let mut it = items.try_iter();
                let failed = it.next().unwrap();
                let marker = failed.expect_err("malformed first item");
                let next = it.next().unwrap().unwrap();
                (category && Error::from(marker).is_type(ScErrorType::Value),
                    code && items.try_get(2).unwrap().is_none(), next, probes)
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("ScErrorType::Value", "ScErrorType::Context"),
        body.replace("ScErrorCode::UnexpectedType", "ScErrorCode::MissingValue"),
        body.replace("probes += 1", "probes += 2"),
        body.replace("items.try_get(2)", "items.try_get(1)"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn sdk_marker_propagates_by_identity_or_the_specific_error_conversion() {
    let body = r#"
        use soroban_sdk::xdr::{ScErrorCode, ScErrorType};
        fn narrow(e: &Env, raw: Val) -> Result<u32, ConversionError> {
            let n = u32::try_from_val(e, &raw)?;
            Ok(n.wrapping_add(1))
        }
        fn promote(e: &Env, raw: Val) -> Result<u32, Error> {
            let n = narrow(e, raw)?;
            Ok(n.wrapping_add(1))
        }
        #[contractimpl] impl Test {
            pub fn check(e: Env) -> (bool, u32)
                reads {} ensures { result == (true, 9u32) }
            {
                let rejected = Val::TRUE.to_val();
                let marker = narrow(&e, rejected).unwrap_err();
                let err = promote(&e, rejected).unwrap_err();
                let expected = Error::from(marker);
                (err == expected && err.is_type(ScErrorType::Value)
                    && err.is_code(ScErrorCode::UnexpectedType),
                    promote(&e, Val::from_u32(7).to_val()).unwrap())
            }
        }"#;
    model(body);
    for bad in [
        body.replace("err == expected", "err != expected"),
        body.replace("UnexpectedType", "MissingValue"),
        body.replace("true, 9u32", "true, 8u32"),
    ] {
        let msg = rejected(&bad);
        assert!(msg.contains("ensures"), "{msg}");
    }
}

#[test]
fn sdk_marker_is_not_a_wire_value_or_a_blanket_residual_conversion() {
    for (signature, statement, reason) in [
        (
            "Result<u32, Fault>",
            "let _ = xs.try_get(0)?; Ok(1)",
            "same error",
        ),
        (
            "Result<u32, ConversionError>",
            "let _ = ys.try_get(0)?; Ok(1)",
            "same error",
        ),
        (
            "Result<u32, Error>",
            "let _ = u8::try_from(500u32)?; Ok(1)",
            "same error",
        ),
        (
            "()",
            "let _: Result<Option<u64>, ConversionError> = ys.try_get(0);",
            "expected",
        ),
        (
            "()",
            "let _: Result<Option<u32>, Error> = xs.try_get(0);",
            "expected",
        ),
        (
            "()",
            "let _: Val = xs.try_get(0).unwrap_err().into_val(&e);",
            "local",
        ),
    ] {
        let src = format!(
            r#"#[contracterror] #[repr(u32)] pub enum Fault {{ Bad = 7 }}
            fn probe(e: Env, xs: Vec<u32>, ys: Vec<u64>) -> {signature} {{ {statement} }}
            #[contractimpl] impl Test {{
                pub fn alive(e: Env, xs: Vec<u32>, ys: Vec<u64>) -> bool {{
                    let _ = probe(e, xs, ys);
                    true
                }}
            }}"#
        );
        let failure = error(&src);
        assert!(failure.contains(reason), "{statement} {failure}");
    }
}

#[test]
fn sdk_marker_on_a_failed_width_check_stays_distinct_from_a_tagged_sdk_error() {
    let body = r#"
        use soroban_sdk::xdr::ScErrorCode;
        #[contractimpl] impl Test {
            pub fn inspect(e: Env) -> bool reads {} ensures { result } {
                let b = Bytes::from_slice(&e, &[1u8, 2, 3]);
                let checked: Result<BytesN<4>, ConversionError> = b.try_into();
                let marker = checked.unwrap_err();
                Error::from(marker).is_code(ScErrorCode::UnexpectedType)
            }
        }"#;
    model(body);
    assert!(rejected(&body.replace("UnexpectedType", "MissingValue")).contains("ensures"));
}
