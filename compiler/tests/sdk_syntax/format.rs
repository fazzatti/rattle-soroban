//! Verify the SDK's guest Debug path and its boundaries. Actual bytes are
//! compared on the host in conversion_methods.rs and drafts.rs.
use crate::{contract, error, model, rejected};
use rattle_soroban::compile_unverified;

fn guest(value: &str, setup: &str) -> String {
    format!(
        r#"
        extern crate alloc;
        use soroban_sdk::{{auth::*, crypto::{{bls12_381::Bls12381Fp, bn254::Bn254Fr}},
            address_payload::AddressPayload, ConversionError, InvokeError}};
        #[contractimpl] impl Test {{
            pub fn view(e: Env, raw: Val) -> Bytes reads {{}} {{
                {setup}
                let text = alloc::format!("{{:?}}", {value});
                Bytes::from_slice(&e, text.as_bytes())
            }}
        }}
    "#
    )
}

#[test]
fn guest_debug_selects_the_sdk_implementation_for_each_field() {
    for ty in [
        "bool",
        "i32",
        "u32",
        "i64",
        "u64",
        "i128",
        "u128",
        "Timepoint",
        "Duration",
        "I256",
        "U256",
        "String",
        "Symbol",
        "Address",
        "MuxedAddress",
        "Executable",
        "Context",
        "Bls12381Fp",
        "Bn254Fr",
        "Map<u32, i32>",
        "Map<u64, i64>",
        "Vec<u32>",
        "Vec<u64>",
        "Vec<i64>",
        "Vec<u128>",
        "Vec<i128>",
        "Bytes",
    ] {
        let setup = format!("let value: {ty} = FromVal::from_val(&e, &raw);");
        let input = contract(&guest("value", &setup));
        compile_unverified(&input).unwrap_or_else(|e| panic!("{ty}: {e}"));
    }

    let setup = "let a: Address = FromVal::from_val(&e, &raw);";
    model(&guest("a.to_payload().unwrap()", setup));
    let setup = "let err: Error = FromVal::from_val(&e, &raw);";
    for value in [
        "err",
        "InvokeError::from(err)",
        "ConversionError::from(err)",
    ] {
        model(&guest(value, setup));
    }
    for value in ["e.events()", "e.logs()", "e.storage()", "raw"] {
        model(&guest(value, ""));
    }
}

#[test]
fn format_uses_the_argument_order_once_and_preserves_escaped_braces() {
    let body = r#"
        extern crate alloc;
        use alloc::format as label;
        #[contractimpl] impl Test {
            pub fn note(e:Env, price:i32, ok:bool) -> (Bytes, u32)
                reads {} ensures { result.1 == 2 && result.0.len() >= 4 }
            {
                let mut n = 0u32;
                let s = label!("{{{1:?}}} {0} {1:?} {ok} {tag}",
                    { n += 1; n }, { n += 1; price }, tag = "units");
                (Bytes::from_slice(&e, s.as_bytes()), n)
            }
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("result.1 == 2", "result.1 == 3")).contains("ensures"));
    model(&guest("raw", "").replace(r#""{:?}", raw"#, r#""""#));
    model(&guest("raw", "").replace(r#""{:?}", raw"#, r#""{} units", i128::MIN"#));
}

#[test]
fn raw_list_templates_evaluate_operands_once_and_keep_distinct_observations() {
    let body = r#"
        extern crate alloc;
        #[contractimpl] impl Test {
            pub fn note(e:Env, a:Vec<Val>, b:Vec<Val>) -> (Bytes, u32)
                reads {} ensures { result.1 == 12 }
                ensures { result.0.len() >= 6 }
            {
                let mut n = 0u32;
                let s = alloc::format!("v={1:?} {0:?} {1:?} {n}!",
                    { n = n*10 + 1; a }, { n = n*10 + 2; b });
                (Bytes::from_slice(&e, s.as_bytes()), n)
            }
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("result.1 == 12", "result.1 == 21")).contains("ensures"));
    for ty in [
        "Vec<Val>",
        "Context",
        "ContractContext",
        "CreateContractWithConstructorHostFnContext",
    ] {
        let setup = format!("let value: {ty} = FromVal::from_val(&e, &raw);");
        let prefixed = guest("value", &setup).replace(r#""{:?}", value"#, r#""label={:?}", value"#);
        model(&prefixed);
    }
}

#[test]
fn authorization_batches_keep_conversion_order_and_never_replay_an_operand() {
    for ty in [
        "ContractContext",
        "Context",
        "CreateContractWithConstructorHostFnContext",
    ] {
        let setup = format!("let value: {ty} = FromVal::from_val(&e, &raw);");
        let body =
            guest("value", &setup).replace(r#""{:?}", value"#, r#""[{value:?} / {value:?}]""#);
        model(&body);
    }
    let body = r#"
        extern crate alloc;
        use soroban_sdk::auth::ContractContext;
        #[contractimpl] impl Test {
            pub fn render(e:Env, raw: Val, items:Vec<Val>) -> (Bytes, u32)
                reads {} ensures { result.1 == 1 } {
                let context: ContractContext = FromVal::from_val(&e, &raw);
                let mut seen=0u32;
                let label=alloc::format!("{1:?}/{0:?}/{1:?}",
                    {seen+=1; items}, context);
                (Bytes::from_slice(&e,label.as_bytes()),seen)
            }
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("result.1 == 1", "result.1 == 2")).contains("ensures"));
}

#[test]
fn format_rejects_unsupported_types_and_misbound_fields() {
    for (args, reason) in [
        ("raw", "literal template"),
        (r#""{:?}",, raw"#, "expected an expression"),
        (r#""{x:?}", x=raw, x=raw"#, "duplicate"),
        (r#""{x:?}", x=raw, raw"#, "positional argument"),
        (r#""{""#, "unclosed"),
        (r#""}""#, "unmatched"),
        (r#""{x+y:?}""#, "invalid format field"),
        (r#""{0:?}""#, "missing format argument"),
        (r#""{:08}", 7u32"#, "width or precision"),
        (r#""{}", e.logs()"#, "guest Debug"),
        (r#""only literal", raw"#, "unused format argument"),
        (r#""{:?}", 1i16"#, "unsupported guest Debug"),
    ] {
        let body = guest("raw", "").replace(r#""{:?}", raw"#, args);
        let msg = error(&body);
        assert!(msg.contains(reason), "{args}: {msg}");
    }
    for (ty, reason) in [
        ("Vec<(u32, u32)>", "unsupported guest Debug collection"),
        ("InvokerContractAuthEntry", "no guest Debug implementation"),
    ] {
        let setup = format!("let value: {ty} = FromVal::from_val(&e, &raw);");
        let msg = error(&guest("value", &setup));
        assert!(msg.contains(reason), "{ty}: {msg}");
    }
}
