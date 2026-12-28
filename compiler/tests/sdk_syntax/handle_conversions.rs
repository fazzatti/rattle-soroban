//! Native Rust traits on the SDK handle types. The paired routing guest
//! covers the same operations with actual address and collection tags.
use crate::{error, model, rejected};

#[test]
fn sdk_error_word_conversions_keep_the_tag_and_discard_conversion_details() {
    let body = r#"#[contractimpl] impl Test {
        pub fn status(n:u32)->u32 reads{} ensures{result == n} {
            let value = Error::from_contract_error(n);
            let raw:&Val = value.as_ref();
            let by_ref: Result<Error, ConversionError> = Error::try_from(raw);
            let duplicate:Error = (*raw).try_into().unwrap();
            if by_ref.unwrap() == duplicate { duplicate.get_code() } else { 0 }
        }
        pub fn decode(v:Val)->bool reads{} ensures{result == (v.get_tag() == 3)} {
            let by_ref = <Error as TryFrom<&Val>>::try_from(&v);
            let owned:Result<Error,_> = v.try_into();
            match by_ref {
                Ok(err) => owned.unwrap().get_code() == err.get_code(),
                Err(failure) => {
                    let normalized = Error::from(failure);
                    !normalized.is_code(ScErrorCode::UnexpectedType)
                },
            }
        }
        pub fn loss(n:u32)->(bool,u32) reads{} ensures{result.0 && result.1 == 2} {
            let mut calls=0u32;
            let failure:ConversionError = ConversionError::from({ calls+=1; Error::from_contract_error(n) });
            let normalized:Error = { calls+=1; failure }.into();
            (normalized.is_type(ScErrorType::Value) && normalized.is_code(ScErrorCode::UnexpectedType),calls)
        }
        pub fn odd(e:Env,n:u32)->bool reads{} ensures{result} {
            let v=Val::from(n);
            let a=Error::try_from_val(&e,&v).unwrap_err();
            let b:Result<Error,ConversionError>=Error::try_from_val(&e,&Error::from_contract_error(n));
            let x:ConversionError = b.unwrap().into();
            let y:ConversionError = Error::from_contract_error(n).try_into().unwrap();
            Error::from(x) == Error::from(a) && Error::from(ConversionError) == Error::from(a)
                && Error::from(y) == Error::from(a)
        }
    }"#;
    model(body);
    assert!(!rejected(&body.replace("result == n", "result != n")).is_empty());
}

#[test]
fn sdk_numeric_borrows_preserve_the_original_value() {
    for ty in ["Timepoint", "Duration", "I256", "U256"] {
        let body = format!(
            r#"#[contractimpl] impl Test {{
            pub fn copy(v:{ty})->({ty},{ty},{ty}) reads{{}}
            ensures{{result.0 == v && result.1 == v && result.2 == v}} {{
                let a = {ty}::from(&v);
                let b:{ty}= (&v).into();
                let c:{ty}= (&v).try_into().unwrap();
                (a,b,c)
            }}
        }}"#
        );
        model(&body);
        assert!(!rejected(&body.replace("result.2 == v", "result.2 != v")).is_empty());
    }
}

#[test]
fn val_views_write_through_and_error_writes_keep_their_tag() {
    let body = r#"#[contractimpl] impl Test {
        pub fn copy(a:Val,b:Val)->(Val,Val) reads{} ensures{result.0==a && result.1==b} {
            let mut word=a;
            let old = *AsRef::<Val>::as_ref(&word);
            let slot:&mut Val=word.as_mut();
            *slot=*b.as_ref();
            (old,word)
        }
        pub fn tracked(n:u32)->u32 reads{} ensures{result==n} {
            let mut error=Error::from_contract_error(42);
            *error.as_mut()=Val::from(Error::from_contract_error(n));
            let mut tmp=Val::VOID.to_val();
            *AsMut::as_mut(&mut tmp) = *Error::as_ref(&error);
            Error::try_from(<Val as AsRef<Val>>::as_ref(&tmp)).unwrap().get_code()
        }
    }"#;
    model(body);
    assert!(!rejected(&body.replace("result.1==b", "result.1!=b")).is_empty());
    assert!(!rejected(&body.replace("result==n", "result!=n")).is_empty());
}

#[test]
fn sdk_word_conversions_reject_implicit_or_unproven_tags() {
    for (stmt, expected) in [
        ("let _ = Error::try_from(&&v);", "no generated"),
        ("let _ = ConversionError::from(&err);", "no generated"),
        ("let _ = Error::try_from(true);", "no generated"),
        (
            "let _ = <Error as TryFrom<Val>>::try_from(7u32);",
            "expected Val",
        ),
        ("let _ = AsRef::<4>::as_ref(&v);", "expected a name"),
        ("let _ = Duration::from(&t);", "expected Duration"),
        ("let _ = Timepoint::from(&&t);", "expected Timepoint"),
        ("*err.as_mut() = v;", "Error tag"),
        ("let _slot = err.as_mut();", "cannot escape"),
        ("*v.as_mut() = v;", "mutable local"),
        (
            "let _ = <Error as AsRef<Val>>::as_ref(&v);",
            "expected a name",
        ),
        ("let _ = AsRef::<Error>::as_ref(&v);", "expected a name"),
        ("let _ = AsRef::as_ref(v);", "as_ref"),
        ("let _ = AsMut::as_mut(&v);", "as_mut"),
        ("*AsMut::as_mut(&err) = Val::from(err);", "expected a name"),
        ("let _ = Symbol::new(&e, t);", "expected Symbol"),
    ] {
        let message = error(&format!(
            "#[contractimpl] impl Test {{ pub fn reject(e:Env, v:Val, t:Timepoint) {{
            let mut err=Error::from_contract_error(3); {stmt}
        }} }}"
        ));
        assert!(message.contains(expected), "{stmt}: {message}");
    }
}

#[test]
fn paired_handle_rules_hold_in_the_emitted_guest() {
    for source in [
        include_str!("../parity/routing/contract.rt"),
        include_str!("../parity/literals/contract.rt"),
    ] {
        let compiled = rattle_soroban::compile(source, true).unwrap();
        let checks = compiled.checks.unwrap();
        rattle_soroban::verifier::verify(&compiled.wasm, &checks.contracts, None).unwrap();
    }
}

#[test]
fn qualified_sdk_traits_check_the_tag_and_preserve_the_selected_width() {
    let body = r#"
        use soroban_sdk::TryFromVal as Decode;
        type Header = BytesN<4>;
        #[contractimpl] impl Test {
            pub fn header(e:Env, b:Header) -> Val
                reads {} ensures { result == b.to_val() }
            {
                let word = <Header as IntoVal<Env,Val>>::into_val(&b,&e);
                let data = <Header as FromVal<Env,Val>>::from_val(&e,&word);
                let encoded = <Val as Decode<Env,&Header>>::try_from_val(&e,&&data).unwrap();
                let checked = <Val as TryIntoVal<Env,Header>>::try_into_val(&encoded,&e).unwrap();
                <Val as soroban_sdk::TryFromVal<Env,Header>>::try_from_val(&e,&checked).unwrap()
            }
            pub fn short(e:Env,b:BytesN<3>) -> bool
                reads {} ensures { result }
            {
                <Header as TryFromVal<Env,Val>>::try_from_val(&e,b.as_val()).is_err()
            }
            pub fn wrong(e:Env,s:Symbol) -> bool
                reads {} ensures { result }
            {
                <Val as TryIntoVal<_, Header>>::try_into_val(&s.to_val(),&e).is_err()
            }
        }
    "#;
    model(body);
    for wrong in [
        body.replace("== b", "!= b"),
        body.replace("is_err()", "is_ok()"),
    ] {
        assert!(rejected(&wrong).contains("ensures"));
    }
}

#[test]
fn partial_qualification_keeps_source_and_destination_inference_separate() {
    let body = r#"
        use core::convert::Infallible;
        #[contractimpl] impl Test {
            pub fn word(e:Env,n:u32)->Val
                reads {} ensures { result == n.to_val() }
            {
                let raw = IntoVal::<Env,Val>::into_val(&n,&e);
                let value: Result<u32,ConversionError> = TryFromVal::<Env,Val>::try_from_val(&e,&raw);
                let back: Val = <u32 as IntoVal<Env,_>>::into_val(&value.unwrap(), &e);
                let check: u32 = <_ as FromVal<Env,_>>::from_val(&e,&back);
                TryIntoVal::<Env,Val>::try_into_val(&check,&e).unwrap()
            }
            pub fn words(e:Env, v:Vec<Val>)->Val
                reads {} ensures { result == v.to_val() }
            {
                let view: Result<Vec<u32>,Infallible> = <Vec<u32> as TryFromVal<Env,&Vec<Val>>>::try_from_val(&e,&&v);
                let erased = <Vec<u32> as IntoVal<Env,Vec<Val>>>::into_val(&view.unwrap(),&e);
                <Vec<Val> as IntoVal<Env,Val>>::into_val(&erased,&e)
            }
            pub fn literal(e:Env)->bool
                reads {} ensures { result }
            {
                let raw = <Val as FromVal<Env,u32>>::from_val(&e,&3);
                let n = <u32 as TryFromVal<Env,Val>>::try_from_val(&e,&raw).unwrap();
                let symbol = <Symbol as TryFromVal<Env,&str>>::try_from_val(&e,&"approve").unwrap();
                n == 3 && symbol == symbol_short!("approve")
            }
            pub fn absent(e:Env)->bool
                reads {} ensures { result }
            {
                let raw = <Val as FromVal<Env,Option<u32>>>::from_val(&e,&None);
                let decoded = <Option<u32> as TryFromVal<Env,Val>>::try_from_val(&e,&raw);
                decoded.unwrap().is_none()
            }
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("n == 3", "n == 4")).contains("ensures"));
}

#[test]
fn qualified_guest_buffers_use_the_declared_encoding_error() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn buffers(e: Env) -> (bool,bool,bool,bool,bool)
                reads {}
                ensures { result.0 }
                ensures { result.1 }
                ensures { result.2 }
                ensures { result.3 }
                ensures { result.4 }
            {
                let data = [1u8,2,3];
                let fixed = <BytesN<3> as FromVal<Env,[u8;3]>>::from_val(&e,b"abc");
                let array: Result<Val,Error> = <[u8;3] as TryIntoVal<Env,Val>>::try_into_val(&data,&e);
                let text: Result<Val,Error> = <Val as TryFromVal<Env,&str>>::try_from_val(&e,&"click");
                let pair: Result<Val,Error> = <(u32,u32) as TryIntoVal<Env,Val>>::try_into_val(&(1,2),&e);
                let slice = <Bytes as FromVal<Env,&[u8]>>::from_val(&e,&&data[1..]);
                let other = <Bytes as FromVal<Env,[u8;2]>>::from_val(&e,&[2,3]);
                let same = slice.len()==2 && other.len()==2
                    && slice.get(0)==other.get(0) && slice.get(1)==other.get(1);
                (fixed.len()==3, array.is_ok(), text.is_ok(), pair.is_ok(), same)
            }
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("&[2,3]", "&[2,4]")).contains("ensures"));
}

#[test]
fn explicit_sdk_parameters_cannot_hide_a_different_type_or_receiver() {
    for (stmt, expected) in [
        ("let _ = <u32 as FromVal<Env,Val>>::try_from_val(&e,&raw);", "use FromVal::from_val"),
        ("let _ = <u32 as FromVal>::from_val(&e,&raw);", "qualify"),
        ("let _ = <u32 as FromVal<Env>>::from_val(&e,&raw);", "two type arguments"),
        ("let _ = <u32 as FromVal<i32,Val>>::from_val(&e,&raw);", "must be Env"),
        ("let _ = <u32 as FromVal<Env,Val>>::from_val(&raw,&raw);", "contract's Env"),
        ("let _ = <Val as IntoVal<Env,u32>>::into_val(raw,&e);", "borrow the source"),
        ("let _ = <BytesN<3> as IntoVal<Env,Val>>::into_val(&b,&e);", "BytesN(3)"),
        ("let _ = <Val as FromVal<Env,BytesN<3>>>::from_val(&e,&b);", "BytesN(3)"),
        ("let _ = <Val as FromVal<Env,Val>>::from_val(&e,&1);", "Val source"),
        ("let _ = <Val as FromVal<Env,&u32>>::from_val(&e,&n);", "&U32"),
        ("let _ = <Val as FromVal<Env,u32>>::from_val(&e,&3usize);", "fixed-width"),
        ("let _ = <Val as FromVal<Env,usize>>::from_val(&e,&n);", "U32 source"),
        ("let _:Val = <u32 as FromVal<Env,Val>>::from_val(&e,&raw);", "returns U32"),
        ("let _:Result<BytesN<3>,_> = <Val as TryIntoVal<Env,BytesN<4>>>::try_into_val(&raw,&e);", "returns BytesN(4)"),
        ("let _ = <Vec<u32> as FromVal<Env,Vec<Val>>>::from_val(&e,&words);", "use &Vec<Val>"),
        ("let _ = <BytesN<4> as FromVal<Env,Bytes>>::from_val(&e,&bytes);", "BytesN::try_from"),
        ("let _ = <Symbol as IntoVal<Env,Symbol>>::into_val(&symbol_short!(\"X\"),&e);", "no identity"),
        ("let _ = <u32 as FromVal<Env,&Val>>::from_val(&e,&&raw);", "no conversion from this reference"),
        ("let _ = <Val as FromVal<Env,&[u8;3]>>::from_val(&e,&&[1u8,2,3]);", "no conversion from this reference"),
        ("let data=[1u8,2]; let _ = <Bytes as FromVal<Env,&[u8]>>::from_val(&e,&data[..]);", "Slice"),
        ("let _ = <Symbol as FromVal<Env,&str>>::from_val(&e,&\"name\"[..]);", "Text"),
        ("let _ = <Val as FromVal<Env,BytesN<3>>>::from_val(&e,&b\"abc\");", "BytesN(3)"),
        ("let _:Result<Val,ConversionError> = <Val as TryFromVal<Env,[u8;3]>>::try_from_val(&e,&[1u8,2,3]);", "Error"),
    ] {
        let msg = error(&format!("#[contractimpl] impl Test {{
            pub fn fail(e:Env, raw:Val, b:BytesN<4>, n:u32, words:Vec<Val>, bytes:Bytes) {{
                {stmt}
            }}
        }}"));
        assert!(msg.contains(expected),"{stmt}: {msg}");
    }
}

#[test]
fn plain_address_conversion_preserves_the_object_without_inventing_an_id() {
    for conversion in [
        "MuxedAddress::from(&a)",
        "From::from(a)",
        "(&a).into()",
        "Into::<MuxedAddress>::into(a)",
        "<MuxedAddress as From<&Address>>::from(&a)",
        "TryFrom::try_from(a).unwrap()",
        "(&a).try_into().unwrap()",
    ] {
        let body = format!(
            "#[contractimpl] impl Test {{
                pub fn route(a:Address)->bool reads {{}} ensures {{ result }} {{
                    let expected=a.clone();
                    let to:MuxedAddress = {conversion};
                    to.address() == expected && to.id().is_none()
                }}
            }}"
        );
        model(&body);
        assert!(!rejected(&body.replace("is_none()", "is_some()")).is_empty());
    }
}

#[test]
fn owned_values_keep_the_same_word_as_their_sdk_views() {
    model(
        r#"#[contractimpl] impl Test {
            pub fn values(f:BytesN<4>, m:Map<Symbol,Val>, v:Vec<u32>, s:String)
                -> (Val, Val, Val, Val, Val)
                reads {}
                ensures { result.0 == f.to_val() && result.1 == m.to_val() }
                ensures { result.2 == v.to_val() && result.3 == s.to_val() }
                ensures { result.4 == f.to_bytes().to_val() }
            {
                let bytes: &Bytes = f.as_ref();
                let data = bytes.clone();
                let map: Result<Val,core::convert::Infallible> = m.try_into();
                (Val::from(f), map.unwrap(), v.into(), Into::into(s), From::from(data))
            }
            pub fn atoms(n:u32, i:i32, yes:bool, e:Error, word:Val) -> (Val, Val, Val, Val, Val, Val)
                reads {}
                ensures { result.0 == n.to_val() && result.1 == i.to_val() && result.2 == yes.to_val() }
                ensures { result.3 == e.to_val() && result.4 == word }
            {
                (Val::from(&n), i.into(), yes.into(), Val::from(&e), Val::from(word), Val::from(()))
            }
        }"#,
    );
}

#[test]
fn vec_views_and_map_encodings_are_infallible_without_narrowing_their_items() {
    let body = r#"
        use core::convert::Infallible;
        #[contractimpl] impl Test {
            pub fn check(e:Env, v:Vec<Val>, m:Map<u32,Val>) -> bool
                reads {} ensures { result }
            {
                let a: Result<Vec<u32>,Infallible> = (&v).try_into_val(&e);
                let words: Result<Vec<Val>,Infallible> = a.unwrap().try_into_val(&e);
                let map: Result<Val,Infallible> = m.try_into_val(&e);
                let opt: Result<Val,Infallible> = Some(m).try_into_val(&e);
                words.is_ok() && map.is_ok() && opt.is_ok()
            }
            pub fn erased(e:Env, m:Map<u32,u32>) -> Map<u32,i32>
                reads {}
            {
                Map::<u32,i32>::from_val(&e, &m.to_val())
            }
        }
    "#;
    model(body);
    assert!(!rejected(&body.replace("map.is_ok()", "map.is_err()")).is_empty());
}

#[test]
fn annotations_resolve_bare_sdk_container_owners() {
    let body = r#"
        use core::convert::Infallible;
        #[contractimpl] impl Test {
            pub fn views(e: Env, words: Vec<Val>, map: Map<u32,u32>, b: BytesN<4>) -> (Val, Val, Val, bool)
                reads {}
                ensures { result.0 == words.to_val() }
                ensures { result.1 == map.to_val() }
                ensures { result.2 == b.to_val() && result.3 }
            {
                let items: Vec<u32> = Vec::from_val(&e, &&words);
                let original: Result<Vec<Val>, Infallible> = Vec::try_from_val(&e, &items);
                let decoded: Map<u32,u32> = Map::from_val(&e, &map.to_val());
                let probe: Result<BytesN<4>,_> = BytesN::try_from_val(&e, &b.to_val());
                let same: BytesN<4> = BytesN::from_val(&e, &b.to_val());
                (Val::from(original.unwrap()), Val::from(decoded), Val::from(same), probe.is_ok())
            }
        }
    "#;
    model(body);
    assert!(!rejected(&body.replace("result.1 == map", "result.1 != map")).is_empty());
}

#[test]
fn projecting_a_converted_word_restores_only_its_original_type() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn round_trip(e: Env, b: BytesN<4>) -> Val
                reads {} ensures { result == b.to_val() }
            {
                let same: Result<BytesN<4>,_> = BytesN::try_from_val(&e, &b.to_val());
                Val::from(same.unwrap())
            }
            pub fn rejected(e: Env, name: Symbol) -> bool
                reads {} ensures { result }
            {
                BytesN::<4>::try_from_val(&e,&name.to_val()).is_err()
            }
            pub fn choose(e:Env, a:BytesN<4>, b:BytesN<3>, fallback:BytesN<4>, short:bool) -> BytesN<4>
                reads {} ensures { if short { result == fallback } else { result == a } }
            {
                let item = if short {
                    BytesN::<4>::try_from_val(&e, &b.to_val())
                } else {
                    BytesN::<4>::try_from_val(&e, &a.to_val())
                };
                item.unwrap_or(fallback)
            }
        }
    "#;
    model(body);
    for wrong in [
        body.replace("result == b", "result != b"),
        body.replace("is_err()", "is_ok()"),
        body.replace("result == fallback", "result == a"),
    ] {
        assert!(rejected(&wrong).contains("ensures"));
    }
    let dynamic = r#"#[contractimpl] impl Test {
        pub fn probe(e:Env, raw: Val)->bool reads {} ensures { result } {
            BytesN::<4>::try_from_val(&e,&raw).is_ok()
        }
    }"#;
    assert!(rejected(dynamic).contains("ensures"));
    assert!(rejected(&dynamic.replace("is_ok()", "is_err()")).contains("ensures"));
}

#[test]
fn a_handle_conversion_evaluates_its_operand_once() {
    let body = r#"
        use core::borrow::Borrow;
        #[contractimpl] impl Test {
            pub fn view(a:BytesN<4>)->(Val,u32)
                reads {}
                ensures { result.1 == 1 && result.0 == a.to_bytes().to_val() }
            {
                let mut calls = 0u32;
                let b:&Bytes = a.borrow();
                let value = Val::from({ calls += 1; b.clone() });
                (value,calls)
            }
        }
    "#;
    model(body);
    assert!(!rejected(&body.replace("== 1", "== 2")).is_empty());
}

#[test]
fn unsupported_sources_cannot_silently_cross_the_wire() {
    for (stmt, expected) in [
        ("let _:Val = a.into();", "no From"),
        ("let _:MuxedAddress = a.into_val(&e);", "MuxedAddress::from"),
        (
            "let _ = Address::try_from_val(&e, &MuxedAddress::from(&a));",
            "destination.address()",
        ),
        ("let _ = Val::from(&v);", "no From"),
        ("let _ = Val::from(&m);", "no From"),
        ("let _ = Val::from(&b);", "no From"),
        ("let _ = Val::from(4u64);", "no From"),
        ("let _ = Val::from(4usize);", "no From"),
        (
            "let _:Map<u32,u32> = Vec::from_val(&e,&raw.to_val());",
            "target",
        ),
        ("let _ = MuxedAddress::from(b);", "no From"),
        ("let _ = <Val as From<String>>::from(b);", "expected String"),
        ("let _:Vec<u32> = raw.into_val(&e);", "borrow a Vec<Val>"),
        (
            "let _ = Vec::<u32>::from_val(&e, &raw);",
            "borrow a Vec<Val>",
        ),
        ("let _:Vec<i32> = v.into_val(&e);", "retype SDK vectors"),
        ("let _:Map<u32,i32> = m.into_val(&e);", "retype an SDK map"),
        (
            "let _: Result<Val,ConversionError> = m.try_into_val(&e);",
            "Infallible",
        ),
        (
            "let _: Result<Vec<Val>,ConversionError> = v.try_into_val(&e);",
            "Infallible",
        ),
        (
            "let _: Result<Val,core::convert::Infallible> = v.try_into_val(&e);",
            "ConversionError(Sdk)",
        ),
    ] {
        let msg = error(&format!(
            "#[contractimpl] impl Test {{
                pub fn fail(e:Env, a:Address, b:Bytes, m:Map<u32,u32>, v:Vec<u32>, raw:Vec<Val>) {{
                    {stmt}
                }}
            }}"
        ));
        assert!(msg.contains(expected), "{stmt}: {msg}");
    }
}

#[test]
fn sdk_identity_conversions_copy_scalars_without_a_wire_round_trip() {
    for ty in ["u32", "u64", "u128", "i32", "i64", "i128", "bool", "Error"] {
        let body = format!(
            r#"#[contractimpl] impl Test {{
            pub fn same(e:Env,v:{ty})->({ty},)
                reads{{}} ensures{{result.0 == v}}
            {{
                let copy: {ty} = <{ty} as IntoVal<Env,{ty}>>::into_val(&v,&e);
                let checked:Result<{ty},ConversionError>=TryFromVal::try_from_val(&e,&copy);
                (checked.unwrap(),)
            }}
        }}"#
        );
        model(&body);
        assert!(rejected(&body.replace("result.0 == v", "result.0 != v"))
            .contains("Verification failed"));
    }
    model(
        r#"#[contractimpl] impl Test {
        pub fn identity(e:Env)->bool reads{} ensures{result}{
            let checked:Result<(),ConversionError> = <() as TryFromVal<Env,()>>::try_from_val(&e,&());
            checked.is_ok()
        }
    }"#,
    );
}

#[test]
fn a_copied_byte_literal_can_be_borrowed_as_a_shorter_sdk_input() {
    let body = r#"#[contractimpl] impl Test {
        pub fn label(e:Env)->u32 reads{} ensures{result == 3} {
            let word=*b"Code";
            let data=<Bytes as FromVal<Env,&[u8]>>::from_val(&e,&&word[1..]);
            data.len()
        }
    }"#;
    model(body);
    assert!(rejected(&body.replace("[1..]", "[..]")).contains("Verification failed"));
}

#[test]
fn wrapper_conversions_emit_the_same_wasm_as_the_sdk_accessors() {
    use crate::{compile_unverified, contract};
    let emit = |src: &str, dst: &str, expr: &str| {
        let body = format!(
            r#"
          type Source = {src};
          #[contractimpl] impl Test {{
            pub fn convert(e:Env, x:Source)->Val {{
                let y:{dst} = {expr};
                y.into_val(&e)
            }}
          }}"#
        );
        compile_unverified(&contract(&body))
            .unwrap_or_else(|msg| panic!("{body}: {msg:?}"))
            .wasm
    };
    for (kind, width) in [
        ("Bls12381Fp", 48),
        ("Bls12381Fp2", 96),
        ("Bls12381G1Affine", 96),
        ("Bls12381G2Affine", 192),
        ("Bn254Fp", 32),
        ("Bn254G1Affine", 64),
        ("Bn254G2Affine", 128),
    ] {
        let fixed = format!("BytesN<{width}>");
        let array = format!("[u8;{width}]");
        let expected = emit(kind, &fixed, "x.into_bytes()");
        for expression in [
            "From::from(x)".to_owned(),
            "BytesN::from(x)".to_owned(),
            "x.into()".to_owned(),
            "x.into_val(&e)".to_owned(),
            "IntoVal::into_val(&x,&e)".to_owned(),
            format!("<{fixed} as From<Source>>::from(x)"),
            format!("<Source as IntoVal<Env,{fixed}>>::into_val(&x,&e)"),
        ] {
            assert_eq!(
                emit(kind, &fixed, &expression),
                expected,
                "{kind} {expression}"
            );
        }
        assert_eq!(
            emit(kind, "Bytes", "From::from(x)"),
            emit(kind, "Bytes", "x.into_bytes().into_bytes()")
        );
        assert_eq!(
            emit(kind, &array, "x.into()"),
            emit(kind, &array, "x.to_array()")
        );
    }
    for kind in ["Bls12381Fr", "Bn254Fr"] {
        let expected = emit("U256", kind, &format!("{kind}::from_u256(x)"));
        for expression in [
            "From::from(x)".to_owned(),
            "x.into()".to_owned(),
            format!("{kind}::from(x)"),
            format!("<Source as Into<{kind}>>::into(x)"),
        ] {
            assert_eq!(emit("U256", kind, &expression), expected);
        }
    }
}

#[test]
fn wrapper_bytes_preserve_identity_and_evaluate_once() {
    let body = r#"
        use soroban_sdk::crypto::bn254::Bn254G1Affine as Point;
        type Encoded = BytesN<64>;
        #[contractimpl] impl Test {
            pub fn encode(e:Env, p:Point)->(Encoded,Encoded,Encoded,u32)
                reads {}
                ensures {result.0 == p.to_bytes() && result.1 == result.0}
                ensures {result.2 == result.0 && result.3 == 1}
            {
                let a = BytesN::from(p.clone());
                let b:Encoded = p.clone().try_into().unwrap();
                let mut count = 0u32;
                let c:Encoded = {count+=1; p}.into_val(&e);
                (a,b,c,count)
            }
        }"#;
    model(body);
    assert!(
        rejected(&body.replace("result.1 == result.0", "result.1 != result.0")).contains("ensures")
    );
    assert!(rejected(&body.replace("result.3 == 1", "result.3 == 2")).contains("ensures"));
}

#[test]
fn wrapper_conversions_reject_wrong_width_borrow_and_reverse_traits() {
    for (expr, diagnostic) in [
        ("let _:BytesN<65>=p.into();", "expected"),
        ("let _:Bytes=BytesN::from(p);", "BytesN::from needs"),
        (
            "let _:Option<BytesN<64>>=BytesN::try_from(p);",
            "BytesN::try_from needs",
        ),
        ("let _=BytesN::<65>::from(p);", "expected"),
        ("let _:[u8;63]=Into::into(p);", "expected"),
        ("let _:BytesN<32>=p.into_val(&e);", "no IntoVal"),
        ("let _:Bytes=Bytes::from(&p);", "owned byte"),
        ("let _:Bytes=From::<&Point>::from(p);", "owned byte"),
        ("let _:Bytes=Bytes::from(f);", "owned byte"),
        ("let _:String=String::from(p);", "owned byte"),
        ("let _:[u8;64]=From::from(p);", ".into()"),
        (
            "let _:BytesN<64>=FromVal::from_val(&e,&p);",
            "cannot convert",
        ),
        (
            "let _:Result<BytesN<64>,_>=p.try_into_val(&e);",
            "cannot convert",
        ),
        ("let _=Bn254Fr::from(&n);", "owned U256"),
        ("let _=<Bn254Fr as From<&U256>>::from(n);", "owned U256"),
        ("let _=<Bn254Fr as From<I256>>::from(n);", "owned U256"),
        (
            "let _=<Bytes as From<Bls12381G1Affine>>::from(p);",
            "expected",
        ),
    ] {
        let msg = error(&format!(
            r#"type Point=Bn254G1Affine; #[contractimpl] impl Test {{
            pub fn reject(e:Env,p:Point,f:Bn254Fr,n:U256) {{ {expr} }}
        }}"#
        ));
        assert!(msg.contains(diagnostic), "{expr}: {msg}");
    }
}

#[test]
fn local_xdr_error_names_cannot_escape_or_match_unrelated_paths() {
    for (source, why) in [
        (
            "pub fn value()->xdr::Error { xdr::Error::Invalid }",
            "convert local XDR errors",
        ),
        (
            "pub fn value()->other::Error { panic!() }",
            "unsupported Soroban type",
        ),
        (
            "pub fn value(x:u32)->Error { Error::from((x,)) }",
            "no generated contract error conversion",
        ),
        (
            "pub fn value()->String { ScErrorCode::BAD[0].name() }",
            "unknown value ScErrorCode::BAD",
        ),
        (
            "pub fn value()->String { Unknown::VARIANTS[0].name() }",
            "unknown value Unknown::VARIANTS",
        ),
        (
            "pub fn value()->String { ScErrorCode::VARIANTS_STR[0].name() }",
            "unknown method name on String",
        ),
    ] {
        let detail = error(&format!(
            "use soroban_sdk::xdr::{{Name,ScErrorCode}}; #[contractimpl]impl Test {{ {source} }}"
        ));
        assert!(detail.contains(why), "{source}: {detail}");
    }
}

#[test]
fn prng_associated_types_and_generators_require_the_right_owner() {
    for projection in ["<u32 as GenRange>::RangeBound", "<u64>::RangeBound"] {
        let detail = error(&format!(
            "use soroban_sdk::prng::GenRange;
            #[contractimpl] impl Test {{ pub fn sample(x:u32)->u32 {{
                let y: {projection} = x; y
            }} }}"
        ));
        assert!(
            detail.contains("unsupported Soroban type"),
            "{projection}: {detail}"
        );
    }
    let detail = error(
        "use soroban_sdk::prng::Gen;
        #[contractimpl]impl Test{pub fn sample(e:Env)->u64 {
            <u64 as Gen>::gen_range(&e.prng(),0..8)
        }}",
    );
    assert!(detail.contains("expected a name"), "{detail}");
}

#[test]
fn an_opaque_field_does_not_inherit_a_scalar_wrapper_conversion() {
    let detail = error(
        "use soroban_sdk::crypto::bls12_381::Bls12381Fp;
        #[contractimpl]impl Test{pub fn view(x:BytesN<48>)->Bls12381Fp {
            Bls12381Fp::from(x)
        }}",
    );
    assert!(
        detail.contains("unsupported constructor Bls12381Fp::from"),
        "{detail}"
    );
}
