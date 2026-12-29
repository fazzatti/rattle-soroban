//! Rust conversion spellings on SDK byte handles and local fixed arrays.
use crate::{error, model, rejected};

#[test]
fn exact_lengths_are_checked_on_all_conversion_paths() {
    for (ty, expr) in [
        ("BytesN<4>", "BytesN::<4>::try_from(raw)"),
        ("BytesN<4>", "BytesN::try_from(&raw)"),
        (
            "BytesN<4>",
            "<BytesN<4> as TryFrom<&Bytes>>::try_from(&raw)",
        ),
        ("BytesN<4>", "TryFrom::try_from(&raw)"),
        ("BytesN<4>", "(&raw).try_into()"),
        ("[u8; 4]", "<[u8; 4]>::try_from(raw)"),
        ("[u8; 4]", "TryInto::<[u8; 4]>::try_into(&raw)"),
        ("[u8; 4]", "TryFrom::<Bytes>::try_from(raw)"),
        ("[u8; 4]", "raw.try_into()"),
    ] {
        let body = format!(
            "#[contractimpl] impl Test {{
                pub fn run(raw:Bytes)->bool
                    reads {{}}
                    ensures {{ result == (raw.len() == 4) }}
                {{
                    let value: Result<{ty}, ConversionError> = {expr};
                    value.is_ok()
                }}
            }}"
        );
        model(&body);
        let e = rejected(&body.replace("== 4", "<= 4"));
        assert!(e.contains("result") || e.contains("ensures"), "{e}");
    }
}

#[test]
fn success_types_can_be_inferred_from_the_enclosing_expression() {
    model(
        r#"
        #[contractimpl] impl Test {
            pub fn fixed(raw: Bytes) -> Option<BytesN<4>>
                reads {}
                ensures { result.is_some() == (raw.len() == 4) }
            {
                raw.try_into().ok()
            }
            pub fn count(raw: Bytes) -> u32
                reads {}
                requires { raw.len() == 4 }
                traps_if { raw.len() != 4 }
            {
                let bytes: [u8;4] = TryFrom::try_from(&raw).expect("header");
                u32::from_be_bytes(bytes)
            }
            pub fn required(raw: Bytes) -> BytesN<4>
                reads {}
                requires { raw.len() == 4 }
                traps_if { raw.len() != 4 }
            {
                raw.try_into().unwrap()
            }
            pub fn choose(raw: Bytes, fallback: BytesN<4>) -> BytesN<4>
                reads {}
                ensures { raw.len() == 4 || result == fallback }
            {
                raw.try_into().unwrap_or(fallback)
            }
        }"#,
    );
}

#[test]
fn from_and_into_copy_only_the_expected_sdk_representation() {
    model(
        r#"
        #[contractimpl] impl Test {
            pub fn words(fixed: BytesN<4>) -> (Bytes, u32, u32)
                reads {}
                ensures { result.0 == fixed.to_bytes() }
                ensures { result.1 == result.2 }
            {
                let raw: Bytes = Into::into(&fixed);
                let a: [u8;4] = From::from(&fixed);
                let b = <[u8;4] as From<BytesN<4>>>::from(fixed);
                (Bytes::from(&raw), u32::from_be_bytes(a), u32::from_be_bytes(b))
            }
            pub fn text(raw: Bytes) -> (Bytes, Val)
                reads {}
                ensures { result.1 == raw.to_val() }
            {
                let label: String = (&raw).into();
                let value: Val = raw.into();
                (Bytes::from(label), value)
            }
        }"#,
    );
}

#[test]
fn a_byte_conversion_cannot_discard_a_width_or_a_declared_error_type() {
    for (stmt, want) in [
        ("let _: [u8;3] = (&fixed).into();", "expected"),
        ("let _: BytesN<4> = raw.into();", "try_from"),
        ("let _: [u8;4] = From::from(raw);", "try_from"),
        (
            "let _: Result<BytesN<4>, Error> = raw.try_into();",
            "expected",
        ),
        (
            "let _: Result<BytesN<4>, _> = val.try_into();",
            "TryFrom<Bytes>",
        ),
        (
            "let _: [u8;4] = <[u8;4] as From<BytesN<8>>>::from(fixed);",
            "expected",
        ),
        ("let _: Bytes = From::from(1u32);", "no byte conversion"),
        ("let _ = <[u8;4]>::try_from(val);", "TryFrom<Bytes>"),
    ] {
        let e = error(&format!(
            "#[contractimpl] impl Test {{
              pub fn run(raw:Bytes,fixed:BytesN<4>,val:Val) {{ {stmt} }}
            }}"
        ));
        assert!(e.contains(want), "{stmt}: {e}");
    }
}

#[test]
fn array_conversions_reject_unrelated_qualified_calls() {
    for method in ["from_val::<u32>", "unchecked_decode"] {
        let diagnostic = error(&format!(
            "#[contractimpl] impl Test {{pub fn read(e:Env,v:Val) {{
             let _ = <[u8;4]>::{method}(&e,&v);
           }} }}"
        ));
        assert!(
            diagnostic.contains("unsupported array function"),
            "{diagnostic}"
        );
    }
}

#[test]
fn xdr_uses_the_declaration_of_the_decoded_type_even_without_an_owner_path() {
    let pair = include_str!("../parity/xdrparts/contract.rt");
    for name in ["pack_code", "unpack_code"] {
        let compiled = rattle_soroban::compile_function(pair, name).unwrap();
        rattle_soroban::verifier::verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
            .unwrap();
    }
    let src = r#"use soroban_sdk::xdr::FromXdr;
        #[contractimpl] impl Test {
            pub fn read(e:Env,bytes:Bytes)->bool reads{} {
                let row=<(u32,bool) as FromXdr>::from_xdr(&e,&bytes);
                row.is_ok()
            }
        }"#;
    model(src);
    for (wrong, reason) in [
        ("<[u8;4]>::from_xdr(&e)", "expects"),
        ("<[u8;4]>::from_xdr(&bytes,&bytes)", "Env"),
        ("<[u8;4]>::from_xdr(&e,&5u32)", "Bytes"),
        ("<[i32;4]>::from_xdr(&e,&bytes)", "arrays are local"),
    ] {
        let why = error(&src.replace("<(u32,bool) as FromXdr>::from_xdr(&e,&bytes)", wrong));
        assert!(why.contains(reason), "{wrong}: {why}");
    }
}

#[test]
fn owned_array_and_typed_buffer_share_the_same_serialization() {
    let src = r#"#[contractimpl] impl Test {
        pub fn pack(e:Env,word:BytesN<4>)->Bytes
            reads{}
            ensures{result == word.to_xdr(&e)}
        {
            let copied = word.to_array();
            copied.to_xdr(&e)
        }
    }"#;
    model(src);
    assert!(rejected(&src.replace("==", "!=")).contains("Verification failed"));
}

#[test]
fn optional_into_val_projects_only_present_borrowed_inputs() {
    let body = r#"#[contractimpl] impl Test {
        pub fn inspect(e:Env,present:bool)->(bool,u32)
            reads {} ensures { result.0 == !present && result.1 == 1 }
        {
            let data=[1u8,2];
            let mut calls=0u32;
            let raw:Result<Val,Error>=if present {
                let saved:Option<&[u8]>=Some(&data[..{calls+=1;0}]);
                saved.try_into_val(&e)
            } else {
                calls+=1;
                None::<&[u8]>.try_into_val(&e)
            };
            (raw.unwrap().is_void(),calls)
        }
    }"#;
    model(body);
    for wrong in [
        body.replace("== !present", "== present"),
        body.replace("calls+=1;0", "calls+=2;0"),
    ] {
        assert!(rejected(&wrong).contains("ensures"), "{wrong}");
    }
}

#[test]
fn borrowed_option_sources_accept_only_their_declared_sdk_input_types() {
    let run = |statement: &str| {
        format!(
            r#"use soroban_sdk::xdr::ToXdr;
        #[contractimpl] impl Test {{
            pub fn encode(e:Env,n:u32) {{
                let data=n.to_be_bytes();
                let label:Option<&str>=Some("é");
                let bytes:Option<&[u8]>=Some(&data[..]);
                {statement}
            }}
        }}"#
        )
    };
    for statement in [
        "let v:Val=Some::<&[u8]>(&data).into_val(&e);",
        "let v:Val=Some::<&str>(\"\").into_val(&e);",
        "let v:Val=None::<&str>.into_val(&e);",
        "let v:Val=Option::<&[u8]>::None.into_val(&e);",
        "let v:Val=<Option<&str> as IntoVal<Env,Val>>::into_val(&label,&e);",
        "let v:Val=<&Option<&str> as IntoVal<Env,Val>>::into_val(&&label,&e);",
        "let v:Bytes=<Option<&[u8]> as ToXdr>::to_xdr(Some(&data),&e);",
        "let v:Val=<Val as FromVal<Env,Option<&[u8]>>>::from_val(&e,&bytes);",
        "let v:Bytes=<Option<&str> as ToXdr>::to_xdr(None,&e);",
        "let v:Bytes=ToXdr::to_xdr(Some(bytes.unwrap()),&e);",
        "let v:Result<Val,Error>=label.try_into_val(&e);",
        "let v:Result<Val,Error>=bytes.try_into_val(&e);",
        "let pair:Option<(&str,i32,u32)>=Some((\"é\",-7,7));let v:Val=pair.into_val(&e);",
        "let v:Val=(label,bytes).into_val(&e);",
    ] {
        crate::compile_unverified(&crate::contract(&run(statement)))
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    for statement in [
        "let v:Val=None::<&[u32]>.into_val(&e);",
        "let v:Val=None::<&mut str>.into_val(&e);",
        "let v:Option<&str>=&label;",
        "let v:Option<&str>=Some(&data[..]);",
        "let v:Option<&[u8]>=None::<&str>;",
        "let v:Val=None::<&[u8;4]>.into_val(&e);",
        "let v:Val=Some::<&[u8]>(data).into_val(&e);",
        "let v:Val=Some::<&str>(&data[..]).into_val(&e);",
        "let v:Result<Val,ConversionError>=label.try_into_val(&e);",
        "let v:Result<Val,ConversionError>=bytes.try_into_val(&e);",
        "let v:Val=<Option<&str> as IntoVal<Env,Val>>::into_val(&bytes,&e);",
        "let v:Bytes=<Option<&str> as ToXdr>::to_xdr(bytes,&e);",
        "let v:Option<(&str,u32)>=Some((\"é\",7i32));",
        "let v:Bytes=label.into_val(&e);",
        "let v:Val=label.into_val(&n);",
        "let v:Option<&str>=Val::VOID.to_val().into_val(&e);",
        "let v:Option<&[u8]>=e.storage().instance().get(&1u32);",
    ] {
        assert!(!error(&run(statement)).is_empty(), "{statement}");
    }
    for sig in [
        "pub fn f(x:Option<&str>){}",
        "pub fn f()->Option<&[u8]>{None}",
    ] {
        error(&format!("#[contractimpl] impl Test {{ {sig} }}"));
    }
}

#[test]
fn extending_bytes_from_a_computed_array_copies_just_the_original_elements() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn packet(e:Env, a:u32, b:u32)->Bytes
                reads {}
                ensures { result.len() == 3 }
                ensures { result.first_unchecked() == 42 }
                ensures { result.last_unchecked() == (b & 255) }
            {
                let mut data = Bytes::from_slice(&e, &[42u8]);
                let mut tail = [a as u8, b as u8];
                data.extend_from_slice(&tail);
                tail[1] = 0;
                assert!(tail[1] == 0);
                data
            }
        }"#;
    model(source);
    model(&source.replace("extend_from_slice", "extend_from_array::<2>"));
    let reversed = source.replace("[a as u8, b as u8]", "[b as u8, a as u8]");
    let reason = rejected(&reversed);
    assert!(reason.contains("ensures"), "{reason}");
}

#[test]
fn a_byte_copy_propagates_invalid_computed_repeat_lengths() {
    let src = r#"
        #[contractimpl] impl Test {
            pub fn fill(e:Env, n:u32)->Bytes {
                let mut data = Bytes::new(&e);
                data.copy_from_slice(0, &[n as u8; 257]);
                data
            }
        }
    "#;
    let msg = error(src);
    assert!(msg.contains("at most 256 elements"), "{msg}");
    rattle_soroban::compile_unverified(&crate::contract(&src.replace("257", "256"))).unwrap();
}
