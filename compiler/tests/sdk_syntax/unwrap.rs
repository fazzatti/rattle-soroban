use crate::{compile_unverified, contract, error, model, rejected};

#[test]
fn infallible_vec_views_preserve_the_word_and_defer_item_checks() {
    let source = r#"
        use soroban_sdk::unwrap::UnwrapInfallible;
        #[contractimpl] impl Test {
            pub fn inspect(e: Env) -> bool
                reads {} ensures { result }
            {
                let raw = Vec::from_array(&e, [Val::TRUE.to_val(), Val::from_u32(7).to_val()]);
                let view = Vec::<u32>::try_from_val(&e, &&raw).unwrap_infallible();
                let words: Result<Vec<Val>, core::convert::Infallible> =
                    Vec::<Val>::try_from_val(&e, &view);
                let back = UnwrapInfallible::unwrap_infallible(words);
                view.try_get(0).is_err() && view.get_unchecked(1) == 7 && back == raw
            }
        }
    "#;
    model(source);
    assert!(rejected(&source.replace("is_err()", "is_ok()")).contains("ensures"));
    assert!(error(&source.replace("&&raw", "&raw")).contains("borrow a Vec<Val>"));
}

#[test]
fn result_inference_preserves_the_associated_error_and_evaluates_once() {
    model(
        r#"
        use soroban_sdk::unwrap::{UnwrapInfallible as Plain, UnwrapOptimized as Fast};
        #[contractimpl] impl Test {
            pub fn lift(e:Env, n:u32) -> (u32,u64)
                reads {} ensures { result.0 == n && result.1 == n as u64 }
            {
                let raw = Vec::from_array(&e, [n.into_val(&e)]);
                let xs: Vec<u32> = (&raw).try_into_val(&e).unwrap_infallible();
                let x = Fast::unwrap_optimized(xs.get(0));
                let y: Result<u64,_> = u64::try_from(x);
                (x, <Result<u64,_> as Plain>::unwrap_infallible(y))
            }
        }
        "#,
    );
}

#[test]
fn qualified_optimized_unwrap_keeps_the_failure_path() {
    let source = r#"
        use soroban_sdk::unwrap::UnwrapOptimized;
        #[contractimpl] impl Test {
            pub fn add(n:u64) -> u64
                ensures {result == n + 1}
                traps_if {n == 18446744073709551615u64}
            { UnwrapOptimized::unwrap_optimized(n.checked_add(1)) }
        }"#;
    for owner in [
        "UnwrapOptimized",
        "soroban_sdk::unwrap::UnwrapOptimized",
        "<Option<u64> as UnwrapOptimized>",
    ] {
        model(&source.replace("{ UnwrapOptimized::", &format!("{{ {owner}::")));
    }
    let storage = r#"#[contractimpl] impl Test {
        pub fn read(e:Env) -> i32 {
            soroban_sdk::unwrap::UnwrapOptimized::unwrap_optimized(e.storage().instance().get(&symbol_short!("X")))
        }
    }"#;
    compile_unverified(&contract(storage)).unwrap();
}

#[test]
fn optimized_message_is_evaluated_after_receiver_even_on_success() {
    let source = r#"
        use soroban_sdk::unwrap::UnwrapOptimized;
        #[contractimpl] impl Test {
            pub fn order() -> u32
                reads {} ensures { result == 12 }
            {
                let mut ticks=0u32;
                let x=UnwrapOptimized::expect_optimized({ticks+=1; Some(4u32)}, {ticks=ticks*10+2; "missing"});
                let reason="bad";
                let y: Result<u32, u32>=Ok(x);
                y.expect_optimized(reason);
                ticks
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("== 12", "== 21")).contains("ensures"));
    assert!(
        error(&source.replace("expect_optimized(reason)", "expect_optimized(x)"))
            .contains("static &str")
    );
}

#[test]
fn infallibility_is_a_type_property_even_when_a_value_is_known_good() {
    for (expr, diagnostic) in [
        ("Some(1u32).unwrap_infallible()", "Infallible"),
        (
            "u32::try_from_val(&e, &v).unwrap_infallible()",
            "Infallible",
        ),
        ("v.try_into_val(&e).unwrap_infallible()", "Infallible"),
        (
            "UnwrapInfallible::unwrap_infallible(u32::try_from(0i32))",
            "Infallible",
        ),
        (
            "let x:Result<u32,u32>=Ok(1); x.unwrap_infallible()",
            "Infallible",
        ),
        ("1u32.unwrap_infallible()", "Option or Result"),
        (
            "UnwrapOptimized::unwrap_optimized(&Some(1u32))",
            "owned value",
        ),
        (
            "UnwrapOptimized::unwrap_optimized::<u32>(Some(1u32))",
            "no type arguments",
        ),
        ("UnwrapOptimized::unwrap_optimized()", "expects 1"),
        (
            "UnwrapInfallible::unwrap_infallible(Some(1u32),1u32)",
            "expects 1",
        ),
        ("Some(1u32).unwrap_infallible::<u32>()", "no type arguments"),
        ("Some(1u32).unwrap_infallible(1u32)", "expects 0"),
        ("Some(1u32).unwrap_optimized::<u32>()", "no type arguments"),
        (
            "<Option<u64> as UnwrapOptimized>::unwrap_optimized(Some(1u32))",
            "U64",
        ),
    ] {
        let e = error(&format!(
            "use soroban_sdk::unwrap::*; #[contractimpl] impl Test {{
                pub fn wrong(e: Env) -> u32 {{ let v:Val=1u32.into_val(&e); {expr} }}
            }}"
        ));
        assert!(e.contains(diagnostic), "{expr}: {e}");
    }
}

#[test]
fn deprecated_panic_alias_uses_the_same_error_and_evaluates_only_on_failure() {
    let source = r#"
        #[contracterror] #[derive(Copy, Clone)] #[repr(u32)]
        pub enum Stop { No = 17 }
        #[contractimpl] impl Test {
            pub fn check(e: Env, ok: bool) -> u32
                requires { ok } traps_if { !ok } ensures { result == 9 }
            {
                if !ok { soroban_sdk::panic_error!(&e,Stop::No); }
                9
            }
        }
    "#;
    model(source);
    let wasm = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    let expected = wasm(&source.replace("panic_error!", "panic_with_error!"));
    assert_eq!(wasm(source), expected);
    let alias = source.replace("soroban_sdk::panic_error!", "stop!");
    assert_eq!(
        wasm(&format!("use soroban_sdk::panic_error as stop;{alias}")),
        expected
    );
    for bad in ["Stop::No", "&e,Stop::No,", "&e,Stop::No,ok"] {
        assert!(error(&source.replace("&e,Stop::No", bad)).contains("panic_error!"));
    }
    assert!(error(&source.replace("&e,Stop::No", "&ok,Stop::No")).contains("Env"));
    assert!(error(&source.replace("Stop::No", "ok")).contains("contract error code"));
}
