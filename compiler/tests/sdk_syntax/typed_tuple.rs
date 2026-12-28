use crate::{compile_unverified, contract, error, model, rejected};

#[test]
fn tuple_probes_trap_on_wrong_arity_but_not_on_a_wrong_tag() {
    let raw = r#"#[contractimpl] impl Test {
        pub fn direct(e:Env, v:Val)->bool requires { true } {
            let decoded:Result<(u32,bool),Error> = v.try_into_val(&e);
            decoded.is_ok()
        }
    }"#;
    for target in [
        "(u32,bool)",
        "Option<(u32,bool)>",
        "Result<(u32,bool),Error>",
        "(u32,(bool,u32))",
    ] {
        let bad = raw.replace("(u32,bool)", target);
        let msg = rejected(&bad);
        assert!(
            msg.contains("under the stated preconditions"),
            "{target} {msg}"
        );
    }
    model(&raw.replace("requires { true }", "reads {}"));
    let from = r#"#[contractimpl] impl Test {
        pub fn cast(e:Env, n:u32)->bool requires { true } ensures { result } {
            let v:Val = n.into_val(&e);
            let decoded:Result<(u32,bool),Error> = v.try_into_val(&e);
            decoded.is_err()
        }
    }"#;
    model(from);
    assert!(rejected(&from.replace("is_err()", "is_ok()")).contains("ensures"));
    model(
        &from
            .replace("n.into_val", "(n,true).into_val")
            .replace("is_err()", "is_ok()"),
    );
}

#[test]
fn tuple_probe_requires_the_observed_width_only_on_the_live_branch() {
    let body = r#"#[contractimpl] impl Test {
        pub fn probe(e:Env, items:Vec<Val>, read:bool)->bool
            requires { !read || items.len() == 2 }
        {
            if !read { return false; }
            let v:Val=items.into_val(&e);
            let decoded:Result<(u32,bool),Error>=v.try_into_val(&e);
            decoded.is_ok()
        }
    }"#;
    model(body);
    for bad in ["items.len() >= 2", "items.len() == 1", "true"] {
        let why = rejected(&body.replace("items.len() == 2", bad));
        assert!(
            why.contains("under the stated preconditions"),
            "{bad} {why}"
        );
    }
    let tuple_struct = format!(
        "#[contracttype] pub struct Quote(pub u32,pub bool); {}",
        body.replace("Result<(u32,bool),Error>", "Result<Quote,ConversionError>")
    );
    model(&tuple_struct);
    assert!(
        rejected(&tuple_struct.replace("== 2", "== 3")).contains("under the stated preconditions")
    );
}

#[test]
fn an_invalid_first_field_prevents_a_nested_unpack() {
    let body = r#"#[contractimpl] impl Test {
        pub fn probe(e:Env, read:bool)->bool requires { !read } traps_if { read } {
            let nested:Val=(1u32,).into_val(&e);
            let first:Val=if read { 8u32.into_val(&e) } else { false.into_val(&e) };
            let words=Vec::from_array(&e,[first,nested]);
            let outer:Val=words.into_val(&e);
            let parsed:Result<(u32,Option<(bool,u32)>),Error>=outer.try_into_val(&e);
            parsed.is_err()
        }
    }"#;
    for source in [
        body.to_string(),
        body.replace("words.into_val", "(first,nested).into_val"),
    ] {
        model(&source);
        let why = rejected(&source.replace("requires { !read }", "requires { true }"));
        assert!(why.contains("under the stated preconditions"), "{why}");
    }
}

#[test]
fn nested_unpack_observes_the_first_declared_error_and_tag() {
    let source = r#"#[contracterror] #[repr(u32)] pub enum PriceError { Expired=3 }
    #[contractimpl] impl Test {
        pub fn probe(e:Env, read:bool)->bool requires { !read } traps_if { read } {
            let nested:Val=(2u32,).into_val(&e);
            let first:Val=if read { Error::from_contract_error(3).to_val() } else { Error::from_contract_error(99).to_val() };
            let words=Vec::from_array(&e,[first,nested]);
            let outer:Val=words.into_val(&e);
            let parsed:Result<(Result<u32,PriceError>,(bool,u32)),Error>=outer.try_into_val(&e);
            parsed.is_err()
        }
    }"#;
    model(source);
    let bad = source.replace("!read }", "true }");
    assert!(rejected(&bad).contains("under the stated preconditions"));
    let boolean = source
        .replace("Result<u32,PriceError>", "Option<bool>")
        .replace(
            "Error::from_contract_error(3).to_val()",
            "Val::VOID.to_val()",
        );
    model(&boolean);
    model(
        &boolean
            .replace("Option<bool>", "Result<bool,Error>")
            .replace(
                "Val::VOID.to_val()",
                "Error::from_contract_error(3).to_val()",
            )
            .replace(
                "Error::from_contract_error(99).to_val()",
                "3u32.into_val(&e)",
            ),
    );
}

#[test]
fn a_known_short_tuple_traps_before_a_lazy_suffix_is_checked() {
    let source = r#"#[contracttype] pub struct Short(pub u32);
        #[contractimpl] impl Test {
        pub fn probe(e:Env, read:bool)->bool requires { !read } traps_if { read } {
            if !read { return true; }
            let outer:Val=Short(9u32).into_val(&e);
            let parsed:Result<(Val,(u32,bool)),Error>=outer.try_into_val(&e);
            parsed.is_err()
        }
    }"#;
    model(source);
    let wrong = source.replace("Short(9u32)", "(9u32, (false,0u32))");
    assert!(rejected(&wrong).contains("traps_if"));
    let bypass = source
        .replace("Short(9u32)", "(false, (9u32,))")
        .replace("(Val,(u32,bool))", "(i32,(u32,bool))");
    model(&bypass.replace("requires { !read } traps_if { read }", "requires { true }"));
}

#[test]
fn the_paired_tuple_and_header_exports_pass_wasm_replay() {
    let source = include_str!("../parity/extensions/contract.rt");
    for name in ["word_prefix", "row", "word_row", "fetch_header"] {
        let compiled = rattle_soroban::compile_function(source, name).unwrap();
        let checks = compiled.checks.unwrap();
        rattle_soroban::verifier::verify(&compiled.wasm, &checks.contracts, None).unwrap();
    }
}

#[test]
fn tuple_and_xdr_forward_typed_errors_through_optional_items_and_first_failure() {
    let body = r#"
        use soroban_sdk::xdr::FromXdr;
        #[contracterror] #[repr(u32)] pub enum Status { Expired = 3 }
        type Price = Result<u32,Status>;
        type Row = (Price, bool);
        type Data = (u32, Option<Row>, Price);
        #[contractimpl] impl Test {
            pub fn decode(e:Env, raw:Val)->u32 {
                let checked: Result<Data,Error> = raw.try_into_val(&e);
                match checked {
                    Ok(_) => 0,
                    Err(reason) => reason.get_code(),
                }
            }
            pub fn stored(e:Env, raw:Bytes)->u32 {
                let saved: Result<Option<Row>,Error> = FromXdr::from_xdr(&e,&raw);
                match saved {
                    Ok(Some((Err(Status::Expired), _))) => 3,
                    Err(reason) => reason.get_code(),
                    _ => 0,
                }
            }
            pub fn direct(e:Env, raw:Val)->u32 {
                let plain: Result<(bool,u32),Error> = TryFromVal::try_from_val(&e,&raw);
                match plain {
                    Ok((_,n)) => n,
                    Err(reason) => reason.get_code(),
                }
            }
            pub fn read(items: Vec<Row>, index:u32)->u32 {
                let hit:Result<Option<Row>,Error> = items.try_get(index);
                match hit {
                    Ok(Some((Ok(n),_))) => n,
                    Err(reason) => reason.get_code(),
                    _ => 0,
                }
            }
            pub fn iter(items:Vec<Row>)->u32 {
                for item in items.try_iter() {
                    if let Err(error) = item { return error.get_code(); }
                }
                0
            }
        }
    "#;
    compile_unverified(&contract(body)).unwrap();
    let invalid = error(&body.replace("Result<Data,Error>", "Result<Data,ConversionError>"));
    assert!(invalid.contains("expected"), "{invalid}");
}

#[test]
fn fixed_words_check_only_the_used_prefix_and_unit_needs_an_empty_array() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn data(e:Env, n:u32, active:bool)->(u32,bool,bool)
                reads {}
                ensures { result.0 == n }
                ensures { result.1 == active }
                ensures { result.2 }
            {
                let words:[Val;3] = (n,active).into_val(&e);
                let item:(u32,bool) = FromVal::from_val(&e,&words);
                (item.0,item.1,words[2].is_void())
            }
            pub fn partial(e:Env,n:u32)->bool
                reads {} ensures { result }
            {
                let raw: Result<[Val;3],Error> = (n,false,true).try_into_val(&e);
                let words = raw.unwrap();
                let pair: Result<(u32,bool),Error> = words.try_into_val(&e);
                let values = pair.unwrap();
                values.0 == n && !values.1 && !words[2].is_void()
            }
            pub fn empty(e:Env)->bool
                reads {} ensures { result }
            {
                let empty:[Val;0] = ().into_val(&e);
                let out:Result<(), Error> = TryFromVal::try_from_val(&e,&empty);
                out.is_ok()
            }
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("result.0 == n", "result.0 != n")).contains("ensures"));
    let bad = error(&body.replace("[Val;0]", "[Val;1]"));
    assert!(bad.contains("[Val; 0]"), "{bad}");
    let big = error(&body.replace("[Val;3]", "[Val;257]"));
    assert!(big.contains("256"), "{big}");
}

#[test]
fn checking_a_short_word_array_can_fail_before_the_out_of_bounds_access() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn check(e:Env, raw:Val)->u32 {
                let words = [raw];
                let row: Result<(u32,bool),Error> = TryFromVal::try_from_val(&e,&words);
                row.unwrap_err().get_code()
            }
            pub fn overrun(e:Env, n:u32)->bool {
                let words:[Val;1] = (n,true).into_val(&e);
                words[0].is_void()
            }
        }
    "#;
    compile_unverified(&contract(body)).unwrap();
}

#[test]
fn invoke_checks_the_bytes_tag_and_width_before_using_the_array() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn fetch(e:Env, dest:Address, name:Symbol, args:Vec<Val>)->u32
                calls { e.invoke_contract::<[u8;4]>(&dest,&name,args) }
                ensures { result == 4 }
            {
                let header = e.invoke_contract::<[u8;4]>(&dest,&name,args);
                header.len() as u32
            }
            pub fn inferred(e:Env, dest:Address, name:Symbol, args:Vec<Val>)->u32
                calls { e.invoke_contract::<[u8;4]>(&dest,&name,args) }
                ensures { result == 4 }
            {
                let header:[u8;4] = e.invoke_contract(&dest,&name,args);
                header.len() as u32
            }
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("result == 4", "result == 3")).contains("ensures"));
    let bad = error(&body.replace("[u8;4]", "[u32;4]"));
    assert!(bad.contains("fixed arrays are local Rust values"), "{bad}");
}

#[test]
fn local_thirteenth_element_never_overflows_a_twelve_field_spec() {
    let row = format!("({})", ["u32"; 13].join(","));
    let source = format!(
        r#"type Row = {row};
        #[contractimpl] impl Test {{
            pub fn last(e:Env, n:u32)->u32 reads{{}} ensures{{result==n}} {{
                let a:Row = (0,1,2,3,4,5,6,7,8,9,10,11,n);
                let words:[Val;13] = a.into_val(&e);
                let b:Row = FromVal::from_val(&e,&words);
                b.12
            }}
        }}"#
    );
    model(&source);
    let wrong = source.replace("b.12", "b.11");
    assert!(rejected(&wrong).contains("Verification failed"));
    for public in [
        "pub fn view(a:Row){}",
        "pub fn view(a:Map<Symbol, Vec<Row>>){}",
        "pub fn view()->Option<Row>{None}",
    ] {
        let why = error(&format!(
            "type Row={row}; #[contractimpl] impl Test {{{public}}}"
        ));
        assert!(why.contains("at most 12 fields"), "{why}");
    }
    let nested = error(&format!(
        "#[contracttype] struct Long {{ a:{row} }} #[contractimpl] impl Test {{pub fn read(){{}}}}"
    ));
    assert!(nested.contains("at most 12 fields"), "{nested}");
    let too_many = source.replace(&row, &format!("({})", ["u32"; 14].join(",")));
    assert!(error(&too_many).contains("unsupported"));
}

#[test]
fn a_typed_first_record_allows_a_nested_tuple_probe() {
    let s = r#"#[contracttype] pub struct Quote(pub u32);
    #[contractimpl] impl Test {
        pub fn check(e:Env,amount:u32)->bool requires { true } {
            let record:Val=Quote(amount).into_val(&e);
            let nested:Val=(amount,false).into_val(&e);
            let words=Vec::from_array(&e,[record,nested]);
            let outer:Val=words.into_val(&e);
            let parsed:Result<(Quote,(u32,bool)),Error>=outer.try_into_val(&e);
            parsed.is_ok()
        }
    }"#;
    model(s);
    let truncated = s.replace("(amount,false)", "(amount,)");
    let why = rejected(&truncated);
    assert!(why.contains("No successful execution"), "{why}");
}

#[test]
fn argument_tuple_fields_use_into_val_after_one_ordered_evaluation() {
    let body = r#"#[contractimpl] impl Test {
        pub fn args(e:Env,n:u32,end:u32)->(Vec<Val>,u32)
            reads {}
            requires { end <= 4 }
            ensures { result.0.len() == 5 && result.1 == 12 }
        {
            let bytes=n.to_be_bytes();
            let label:&str="é";
            let mut order=0u32;
            let list:Vec<Val>=(order,{order+=1;bytes},
                &bytes[..{order=order*10+2;end as usize}],label,order).into_val(&e);
            (list,order)
        }
    }"#;
    model(body);
    for bad in [
        body.replace("order+=1", "order+=2"),
        body.replace("== 5", "== 4"),
    ] {
        assert!(rejected(&bad).contains("ensures"), "{bad}");
    }
    let unbounded = body.replace("requires { end <= 4 }", "requires { true }");
    assert!(rejected(&unbounded).contains("under the stated preconditions"));
}

#[test]
fn argument_tuple_authorization_keeps_the_wire_order_and_arity() {
    let body = r#"#[contractimpl] impl Test {
        pub fn pay(e:Env, owner:Address, word:BytesN<4>, n:u32)
            requires_auth { owner.require_auth_for_args(vec![&e, word.clone().into_val(&e), n.into_val(&e)]) }
        {
            let a=word.to_array();
            owner.require_auth_for_args((a,n).into_val(&e));
        }
    }"#;
    model(body);
    model(&body.replace(
        "owner.require_auth_for_args((a,n)",
        "let fields=(a,n); owner.require_auth_for_args(fields",
    ));
    rejected(&body.replace("(a,n)", "(n,a)"));
    rejected(&body.replace("(a,n)", "(a,)"));
}

#[test]
fn literal_argument_lists_keep_the_sdk_arity_and_item_checks() {
    let make = |value: &str, dest: &str| {
        format!(
            "#[contractimpl] impl Test {{ pub fn args(e:Env,n:u32)->{dest} {{
            let row=n.to_be_bytes();let title:&str=\"é\";{value}
        }} }}"
        )
    };
    let fields = std::iter::repeat_n("n", 13).collect::<Vec<_>>().join(",");
    for value in [
        format!("({fields}).into_val(&e)"),
        "().into_val(&e)".to_string(),
        "(title,(row,&row[1..])).into_val(&e)".to_string(),
    ] {
        for dest in ["Vec<Val>", "Val"] {
            compile_unverified(&contract(&make(&value, dest))).unwrap();
        }
    }
    for (value, why) in [
        (format!("({fields},n).into_val(&e)"), "13"),
        ("(n,).into_val::<u32>(&e)".into(), "type arguments"),
        ("([1u32,2u32],n).into_val(&e)".into(), "arrays are local"),
        ("(row,n).into_val(&n)".into(), "Env"),
        ("(row,n).into_val(&e,n)".into(), "expects 1"),
    ] {
        let msg = error(&make(&value, "Vec<Val>"));
        assert!(msg.contains(why), "{value}: {msg}");
    }
}
