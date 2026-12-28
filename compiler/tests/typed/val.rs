use crate::{compile, compile_unverified, contract, diagnostic, model, proof_error};

#[test]
fn sdk_payloads_include_the_full_discriminant_and_major() {
    for (variant, expected) in [
        ("FALSE", 0u64),
        ("TRUE", 1),
        ("VOID", 2),
        ("I32_ZERO", 5),
        ("I32_MIN", (1 << 63) | 5),
        ("I32_MAX", (i32::MAX as u64) << 32 | 5),
        ("U32_ZERO", 4),
        ("U32_MIN", 4),
        ("U32_ONE", 1 << 32 | 4),
        ("U32_MAX", (u32::MAX as u64) << 32 | 4),
    ] {
        let body = format!("#[contract] pub fn word()->u64 ensures {{ result == {expected} }} {{ soroban_sdk::Val::{variant}.to_val().get_payload() }}");
        assert!(model(&body).contains("word"), "{variant}");
    }
    assert!(model("#[contract] pub fn positive(x:u32)->bool ensures { result } { Val::from_u32(x).to_val().is_good() }").contains("positive"));
}

#[test]
fn immediate_integers_never_match_boolean_or_void_words() {
    let body = r#"#[contract] pub fn check(n:u32, i:i32, flag:bool) -> bool
        ensures { result }
        {
            let u = Val::from_u32(n).to_val();
            let s = Val::from_i32(i).to_val();
            let b = Val::from_bool(flag).to_val();
            let v = Val::from_void().to_val();
            !u.is_void() && !u.is_true() && !u.is_false()
            && !s.is_void() && !s.is_true() && !s.is_false()
            && b.is_true() == flag && b.is_false() != flag && !b.is_void()
            && v.is_void() && !v.is_true() && !v.is_false()
        }"#;
    model(body);
    let wrong = proof_error(&body.replace("!u.is_void()", "u.is_void()"));
    assert!(wrong.contains("Verification failed"), "{wrong}");
}

#[test]
fn a_round_trip_preserves_the_original_val_including_host_identity() {
    model(
        r#"#[contract] pub fn echo(v: Val) -> Val
        ensures { result == v }
        ensures { result.shallow_eq(&v) }
        { let bits = v.get_payload(); Val::from_payload(bits) }"#,
    );
    model(
        r#"#[contract] pub fn bits(flag:bool, x:u64)->bool
        ensures { result == (if flag { x == 2 } else { false }) }
        { let v = if flag { Val::from_payload(x) } else { Val::FALSE.to_val() }; v.is_void() }"#,
    );
    model(
        r#"#[contract] pub fn copied(values: Vec<Val>) -> bool
        requires { values.len() > 0 }
        ensures { result }
        {
            let current = values.get_unchecked(0);
            let saved = current.get_payload();
            Val::from_payload(saved).shallow_eq(&current)
        }"#,
    );
    assert!(proof_error("#[contract] pub fn test(x:u64)->bool ensures { result } { Val::from_payload(x).is_good() }").contains("Verification failed"));
}

#[test]
fn the_prover_does_not_assume_an_object_handle_from_its_contents() {
    assert!(proof_error("#[contract] pub fn test(x: Bytes)->u64 ensures { result == 72 } { x.to_val().get_payload() }").contains("Verification failed"));
    assert!(proof_error("#[contract] pub fn test(x: Vec<Val>)->u64 ensures { result == 0 } { x.get(0).unwrap().get_payload() }").contains("Verification failed"));
}

#[test]
fn a_forged_handle_cannot_participate_in_proofs_of_live_values() {
    for code in [
        "Val::from_payload(x)",
        "if flag { v } else { Val::from_payload(x) }",
        "if flag { Val::from_payload(x) } else { v }",
        "Val::from_payload(v.get_payload() ^ x)",
        "Val::from_payload(Val::from_payload(x).get_payload())",
    ] {
        let source = contract(&format!(
            "#[contract] pub fn bad(x:u64, flag:bool, v: Val)->Val reads {{}} {{ {code} }}"
        ));
        compile_unverified(&source).unwrap();
        let err = compile(&source, true)
            .err()
            .expect("forged handle accepted");
        assert!(err.contains("raw payload"), "{code}: {err}");
    }
    let source = contract(
        "#[contract] pub fn bad(x:u64)->(Val, u64) reads {} { (Val::from_payload(x), x) }",
    );
    compile_unverified(&source).unwrap();
    assert!(compile(&source, true)
        .err()
        .unwrap()
        .contains("raw payload"));
}

#[test]
fn xdr_constructor_arguments_are_checked_and_evaluated() {
    for value in [
        "Bool(true)",
        "U32(7)",
        "I32(-1)",
        "U64(4)",
        "I64(-9)",
        "Void",
    ] {
        model(&format!("#[contract] pub fn test()->bool ensures {{ result }} {{ Val::can_represent_scval_recursive(&ScVal::{value}) }}"));
    }
    model("#[contract] pub fn test()->bool ensures { !result } { Val::can_represent_scval(&ScVal::LedgerKeyContractInstance) }");
    model("#[contract] pub fn test(x:u64)->bool traps_if { x == 0 } ensures { result } { Val::can_represent_scval(&ScVal::U64(3 / x)) }");
}

#[test]
fn reject_unsupported_xdr_and_val_shapes_at_their_source() {
    for (expression, message) in [
        (
            "Val::can_represent_scval_type(ScValType::Missing)",
            "ScValType",
        ),
        (
            "Val::can_represent_scval(ScVal::Unknown)",
            "ScVal constructor",
        ),
        ("Val::can_represent_scval(&ScVal::U32(true))", "expected"),
        (
            "Val::can_represent_scval(&ScVal::Invalid(0))",
            "scalar ScVal",
        ),
        ("Val::from_unknown(0).is_true()", "unknown Val constructor"),
        ("Val::MISSING.to_val().is_true()", "unknown Val constant"),
        ("Val::from_void(0).is_void()", "expects 0"),
        ("Val::from_payload(0).is_object(3)", "expects 0"),
        ("Val::from_payload(0).shallow_eq()", "expects 1"),
    ] {
        let err = diagnostic(&format!(
            "#[contract] pub fn test()->bool {{ {expression} }}"
        ));
        assert!(err.contains(message), "{expression}: {err}");
    }
}

#[test]
fn spec_qualifiers_and_declarations_are_resolved_before_embedding_bytes() {
    for (id, len) in [
        ("soroban_sdk::auth::Context::spec_xdr", 704),
        ("auth::ContractContext::spec_xdr", 308),
        ("soroban_sdk::ContractExecutable::spec_xdr", 468),
        ("token::TokenFnSpec::spec_xdr_balance", 200),
        ("soroban_sdk::token::TokenFnSpec::spec_xdr_balance", 200),
    ] {
        model(&format!(
            "#[contract] pub fn check()->u32 ensures {{ result == {len} }} {{ {id}().len() }}"
        ));
    }
    for id in [
        "token::ContractContext",
        "auth::Executable",
        "soroban_sdk::Context",
        "auth::TokenFnSpec",
    ] {
        diagnostic(&format!(
            "#[contract] pub fn check()->Bytes {{ {id}::spec_xdr() }}"
        ));
    }
    diagnostic("#[contracttype] pub struct Context { pub id: u32 } #[contract] pub fn check()->Bytes { Context::spec_xdr() }");
    assert!(
        diagnostic("#[contract] pub fn check()->Bytes { Context::spec_xdr(0) }")
            .contains("expects 0")
    );
}
