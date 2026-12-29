//! The guest constructor is a host call even for malformed short Symbols.
use crate::{error, model, rejected};

#[test]
fn paired_symbol_guards_survive_independent_wasm_replay() {
    let source = include_str!("../parity/extensions/contract.rt");
    for method in ["as_symbol", "approval_tag"] {
        let proof = rattle_soroban::compile_function(source, method).unwrap();
        let checks = proof.checks.unwrap();
        rattle_soroban::verifier::verify(&proof.wasm, &checks.contracts, None).unwrap();
    }
}

#[test]
fn borrowed_text_conversions_keep_the_exact_symbol_bytes() {
    for (ty, conversion, value, check) in [
        (
            "Result<Symbol, ConversionError>",
            r#"Symbol::try_from_val(&e,&"approve")"#,
            "approve",
            "name.unwrap()",
        ),
        (
            "Result<Symbol, _>",
            r#"TryFromVal::try_from_val(&e,(&""))"#,
            "",
            "name.unwrap()",
        ),
        (
            "Result<Symbol, _>",
            r#"TryIntoVal::try_into_val(&"X_42",&e)"#,
            "X_42",
            "name.unwrap()",
        ),
        (
            "Result<Symbol, ConversionError>",
            r#""transfer1".try_into_val(&e)"#,
            "transfer1",
            "name.unwrap()",
        ),
        (
            "Symbol",
            r#"Symbol::from_val(&e,&"approve_10")"#,
            "approve_10",
            "name",
        ),
        ("Symbol", r#"FromVal::from_val(&e,&"a_b")"#, "a_b", "name"),
        ("Symbol", r#"IntoVal::into_val(&"x1",&e)"#, "x1", "name"),
        (
            "Symbol",
            r#""0123456789abcdef0123456789abcdef".into_val(&e)"#,
            "0123456789abcdef0123456789abcdef",
            "name",
        ),
        (
            "Symbol",
            r#""one".try_into_val(&e).unwrap()"#,
            "one",
            "name",
        ),
    ] {
        let body = format!(
            r#"#[contractimpl] impl Test {{
                pub fn label(e:Env)->bool reads {{}} ensures {{ result }} {{
                    let name: {ty} = {conversion};
                    {check} == Symbol::new(&e,"{value}")
                }}
            }}"#
        );
        model(&body);
        let wrong = body.replace("== Symbol::new", "!= Symbol::new");
        let err = rejected(&wrong);
        assert!(
            err.contains("result") || err.contains("ensures"),
            "{conversion}: {err}"
        );
    }
}

#[test]
fn a_bad_literal_aborts_instead_of_producing_a_local_error() {
    for value in [
        "a-b",
        "a b",
        "x\0y",
        "café",
        "invalid.long",
        "0123456789abcdef0123456789abcdef0",
    ] {
        let body = format!(
            r#"#[contractimpl] impl Test {{
                pub fn label(e:Env, bad:bool)->bool
                    reads {{}}
                    traps_if {{ bad }}
                    ensures {{ result }}
                {{
                    if bad {{
                        Symbol::try_from_val(&e,&{value:?}).is_err()
                    }} else {{
                        Symbol::try_from_val(&e,&"ok").is_ok()
                    }}
                }}
            }}"#
        );
        model(&body);
        let err = rejected(&body.replace("traps_if { bad }", "traps_if { !bad }"));
        assert!(!err.is_empty(), "{value:?}");
    }
}

#[test]
fn sdk_string_inside_val_is_a_recoverable_wrong_tag() {
    let body = r#"#[contractimpl] impl Test {
        pub fn wrong_tag(e:Env)->bool reads {} ensures { result } {
            let raw: Val = String::from_str(&e,"approve").into_val(&e);
            let decoded: Result<Symbol,ConversionError> = Symbol::try_from_val(&e,&raw);
            decoded.is_err()
        }
    }"#;
    model(body);
    assert!(!rejected(&body.replace("is_err()", "is_ok()")).is_empty());
}

#[test]
fn symbol_conversion_requires_borrowed_text_and_conversion_error() {
    for (stmt, want) in [
        (r#"let _ = Symbol::try_from_val(&e,"missing");"#, "borrow"),
        (
            r#"let _ = Symbol::try_from_val(&e,&b"approve");"#,
            "cannot convert",
        ),
        (
            r#"let _ = Symbol::try_from_val(&e,&String::from_str(&e,"approve"));"#,
            "cannot convert",
        ),
        (
            r#"let _:Result<Symbol,Error> = "approve".try_into_val(&e);"#,
            "expected",
        ),
        (r#"let _ = symbol_short!("a-b");"#, "invalid Symbol"),
        (r#"let _ = Symbol::new(&e,"a-b");"#, "invalid Symbol"),
    ] {
        let why = error(&format!(
            "#[contractimpl] impl Test {{ pub fn bad(e:Env) {{ {stmt} }} }}"
        ));
        assert!(why.contains(want), "{stmt}: {why}");
    }
}

#[test]
fn borrowed_names_are_encoded_canonically_after_binding_and_slicing() {
    for conversion in [
        r#"Symbol::try_from_val(&e,&local).unwrap()"#,
        r#"Symbol::new(&e,local)"#,
        r#"Symbol::from_val(&e,&local)"#,
        r#"local.into_val(&e)"#,
    ] {
        let body = format!(
            r#"#[contractimpl] impl Test {{
            pub fn pick(e:Env)->Symbol
                reads{{}}
                ensures{{result == symbol_short!("Ab_Z0")}}
                ensures{{result.len() == 5}}
            {{
                let local="Ab_Z0";
                {conversion}
            }}
        }}"#
        );
        model(&body);
        assert!(!rejected(&body.replacen("Ab_Z0", "Ab_Z1", 1)).is_empty());
    }
}

#[test]
fn the_dynamic_symbol_must_preserve_every_digit_and_the_kind_of_its_val() {
    let src = include_str!("../parity/extensions/contract.rt");
    for method in ["prefix", "ticket"] {
        let proof = rattle_soroban::compile_function(src, method).unwrap();
        rattle_soroban::verifier::verify(&proof.wasm, &proof.checks.unwrap().contracts, None)
            .unwrap();
    }
    for (find, change) in [
        ("result.0.len() == n", "result.0.len() < n"),
        ("result.1 == (n > 9)", "result.1 == (n >= 9)"),
        ("traps_if { n > 32 }", "traps_if { n >= 32 }"),
    ] {
        let changed = src.replace(find, change);
        assert_ne!(changed, src);
        let proof = rattle_soroban::compile_function(&changed, "prefix").unwrap();
        let err =
            rattle_soroban::verifier::verify(&proof.wasm, &proof.checks.unwrap().contracts, None)
                .unwrap_err();
        assert!(err.to_string().contains("Verification failed"), "{err}");
    }
}

#[test]
fn a_symbol_length_must_hold_on_every_successful_text_path() {
    let body = r#"#[contractimpl] impl Test {
        pub fn run(e:Env, code:BytesN<4>)->Symbol
            reads{} ensures{ result.len() == 4 }
        {
            let bytes=code.to_array();
            let name=core::str::from_utf8(&bytes).unwrap();
            Symbol::new(&e,name)
        }
    }"#;
    let source = model(body);
    let claim = source.split("claim_run_0").nth(1).unwrap();
    assert!(
        claim.contains("result ≡ 4") && claim.contains("\n    4\n"),
        "{source}"
    );
    assert!(rejected(&body.replace("== 4", "== 5")).contains("Verification failed"));
    let fallback = body.replace("unwrap()", r#"unwrap_or("Q")"#);
    assert!(rejected(&fallback).contains("Verification failed"));
    let fallback = body
        .replace("code:BytesN<4>", "code:BytesN<4>, swap:bool")
        .replace(
            "Symbol::new(&e,name)",
            r#"let chosen=if swap {name} else {"Q"};Symbol::new(&e,chosen)"#,
        );
    assert!(rejected(&fallback).contains("Verification failed"));
}

#[test]
fn a_rejected_leading_digit_cannot_change_the_other_symbols_length_or_wire_tag() {
    let src = r#"#[contractimpl] impl Test {
        pub fn run(e:Env,bad:bool)->(u32,bool)
            reads {}
            traps_if { bad }
            ensures { result.0 == 9 }
            ensures { !result.1 }
        {
            let invalid = "-abcdefghi";
            let label = if bad { Symbol::new(&e,invalid) } else { symbol_short!("abcdefghi") };
            (label.len(), label.to_val().is_object())
        }
    }"#;
    let reversed = src.replace(
        r#"if bad { Symbol::new(&e,invalid) } else { symbol_short!("abcdefghi") }"#,
        r#"if !bad { symbol_short!("abcdefghi") } else { Symbol::new(&e,invalid) }"#,
    );
    for body in [src, reversed.as_str()] {
        let source = model(body);
        let claim = source.split("claim_run_0").nth(1).unwrap();
        assert!(
            claim.contains("result ≡ 9") && claim.contains("\n    9\n"),
            "{source}"
        );
        for wrong in [
            body.replace("== 9", "== 10"),
            body.replace("!result.1", "result.1"),
            body.replace("== 9", "== 10")
                .replace("!result.1", "result.1"),
            body.replace("traps_if { bad }", "traps_if { !bad }"),
        ] {
            assert!(rejected(&wrong).contains("Verification failed"));
        }
    }
}

#[test]
fn the_thirty_third_byte_cannot_alias_a_complete_symbol_inside_a_tuple() {
    let src = r#"#[contractimpl] impl Test {
        pub fn run(e:Env, bad:bool)->u32
            reads {} traps_if { bad } ensures { result == 32 }
        {
            let long = "0123456789abcdef0123456789abcdef0";
            let pair = if bad {
                (Symbol::new(&e, long), true)
            } else {
                (Symbol::new(&e, "0123456789abcdef0123456789abcdef"), true)
            };
            pair.0.len()
        }
    }"#;
    model(src);
    assert!(rejected(&src.replace("== 32", "== 33")).contains("Verification failed"));
}

#[test]
fn a_valid_choice_keeps_the_selected_symbols_own_payload() {
    let src = r#"#[contractimpl] impl Test {
        pub fn run(e:Env, wide:bool)->(u32,bool,bool)
            reads {}
            ensures { result.0 == if wide { 10 } else { 9 } }
            ensures { result.1 == wide }
            ensures { result.2 != wide }
        {
            let name = if wide {
                Symbol::new(&e, "authorized")
            } else {
                symbol_short!("authorize")
            };
            let word = name.to_val();
            (name.len(), word.is_object(), word.shallow_eq(&symbol_short!("authorize").to_val()))
        }
    }"#;
    model(src);
    for wrong in [
        src.replace("if wide { 10 } else { 9 }", "10"),
        src.replace("result.1 == wide", "result.1 != wide"),
        src.replace("result.2 != wide", "result.2 == wide"),
    ] {
        assert!(rejected(&wrong).contains("Verification failed"));
    }

    // An arbitrary symbol from the caller may have an object handle.
    let unknown = src
        .replace("e:Env, wide", "caller:Symbol, wide")
        .replace(r#"Symbol::new(&e, "authorized")"#, "caller")
        .replace("result.0 == if wide { 10 } else { 9 }", "result.0 <= 32")
        .replace("result.1 == wide", "!result.1")
        .replace("ensures { result.2 != wide }", "");
    assert!(rejected(&unknown).contains("Verification failed"));
}

#[test]
fn the_same_symbol_keeps_its_word_but_distinct_constructors_do_not_share_one() {
    let src = r#"#[contractimpl] impl Test {
        pub fn run(e:Env, choose:bool)->bool reads {} ensures { result } {
            let text = "authorized";
            let first = Symbol::new(&e,text);
            let second = Symbol::new(&e,"authorized");
            let selected = if choose { first.clone() } else { second.clone() };
            let word = if choose { first.to_val() } else { second.to_val() };
            let saved = selected.clone();
            first == second && saved.to_val().is_object() &&
                word.shallow_eq(&saved.to_val()) &&
                saved.to_val().get_payload() == selected.to_val().get_payload()
        }
    }"#;
    model(src);
    for wrong in [
        src.replace("word.shallow_eq", "first.to_val().shallow_eq"),
        src.replace("word.shallow_eq", "second.to_val().shallow_eq"),
        src.replace(
            "first == second",
            "!first.to_val().shallow_eq(&second.to_val())",
        ),
        src.replace(
            "let saved = selected.clone();",
            "let saved = Symbol::new(&e,text);",
        ),
    ] {
        assert!(rejected(&wrong).contains("Verification failed"));
    }
}

#[test]
fn local_symbol_copies_survive_reassignment_but_host_reads_can_reissue_handles() {
    let src = r#"#[contractimpl] impl Test {
        pub fn run(e:Env, change:bool)->bool reads {} ensures { result } {
            let mut current = Symbol::new(&e,"authorized");
            let original = current.clone();
            let prior = current.to_val();
            if change { current = symbol_short!("new"); }
            prior.shallow_eq(&original.to_val()) &&
                current.to_val().shallow_eq(&prior) == !change
        }
    }"#;
    model(src);
    assert!(rejected(&src.replace("== !change", "== change")).contains("Verification failed"));
    let through_host = r#"#[contractimpl] impl Test {
        pub fn run(e:Env)->(bool,bool) reads {} ensures { result.0 } {
            let s = Symbol::new(&e,"authorized");
            let items = vec![&e, s.clone()];
            let fetched = items.get_unchecked(0);
            (fetched.to_val().is_object(), fetched.to_val().shallow_eq(&s.to_val()))
        }
    }"#;
    model(through_host);
    assert!(rejected(&through_host.replace("result.0", "result.1")).contains("Verification failed"));
}

#[test]
fn alternative_utf8_labels_use_every_digit_across_the_object_boundary() {
    for (a, b) in [
        ("_0", "_Z"),
        ("A_9a", "a_9A"),
        ("abcdefghij", "abcdefghik"),
        (
            "_0123456789ABCDEFGHIJKLMNOPQRSTU",
            "_0123456789ABCDEFGHIJKLMNOPQRSTV",
        ),
    ] {
        let src = format!(
            r#"#[contractimpl] impl Test {{
            pub fn run(e:Env,up:bool)->bool reads{{}} ensures{{result == up}} {{
                let text=if up {{"{a}"}} else {{"{b}"}};
                let label:Symbol=text.into_val(&e);
                label==Symbol::new(&e,"{a}")
            }}
        }}"#
        );
        model(&src);
        assert!(
            rejected(&src.replace("result == up", "result != up")).contains("Verification failed")
        );
    }
}
