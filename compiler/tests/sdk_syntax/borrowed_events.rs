//! Exported SDK arguments are decoded by value before the generated
//! wrapper borrows them. An event may also borrow for its local lifetime.
use crate::{error, model, rejected};
use rattle_soroban::{compile, compile_unverified, inspect_sdk_wasm, verifier::verify};
use stellar_xdr::{ScSpecEntry, ScSpecEventParamLocationV0, ScSpecTypeDef};

#[test]
fn eventmap_guest_uses_plain_abi_values_and_full_event_specs() {
    let source = include_str!("../parity/eventmaps/contract.rt");
    let guest = compile(source, true).unwrap();
    assert_eq!(guest.wasm, compile_unverified(source).unwrap().wasm);
    verify(&guest.wasm, &guest.checks.unwrap().contracts, None).unwrap();
    let info = inspect_sdk_wasm(&guest.wasm).unwrap();
    let mut matched = 0;
    for entry in &info.specification {
        match entry {
            ScSpecEntry::FunctionV0(f) if f.name.0.as_slice() == b"fill" => {
                assert_eq!(f.inputs.len(), 4);
                assert_eq!(f.inputs[0].type_, ScSpecTypeDef::Address);
                assert_eq!(f.inputs[3].type_, ScSpecTypeDef::U32);
                matched += 1;
            }
            ScSpecEntry::EventV0(e) if e.name.as_slice() == b"Fill" => {
                assert_eq!(e.prefix_topics.len(), 2);
                assert_eq!(e.params.len(), 4);
                assert_eq!(e.params[0].type_, ScSpecTypeDef::Address);
                assert_eq!(e.params[3].type_, ScSpecTypeDef::U32);
                assert_eq!(e.params[0].location, ScSpecEventParamLocationV0::TopicList);
                assert_eq!(e.params[3].location, ScSpecEventParamLocationV0::Data);
                matched += 1;
            }
            ScSpecEntry::EventV0(e) if e.name.as_slice() == b"OrderPage" => {
                assert_eq!(e.prefix_topics.len(), 1);
                assert_eq!(e.params.len(), 12);
                assert!(e
                    .params
                    .iter()
                    .all(|p| p.location == ScSpecEventParamLocationV0::TopicList));
                matched += 1;
            }
            _ => {}
        }
    }
    assert_eq!(matched, 3);
    let schema = rattle_soroban::interface(&guest.wasm, "HistoryApi").unwrap();
    assert!(schema.source.contains("struct OrderPage"));
    let (_, methods) = schema.source.split_once("#[contractinterface]").unwrap();
    let checked = compile_unverified(&format!("{source}\n#[contractinterface]{methods}")).unwrap();
    assert_eq!(guest.wasm, checked.wasm);
}

#[test]
fn a_bound_unit_event_can_be_observed_and_published_without_braces() {
    model(
        r#"
        #[contractevent(data_format="single-value")] struct Halted;
        #[contractimpl] impl Test {
            pub fn stop(e:Env) -> Val emits { Halted() } {
                let signal=Halted;
                e.events().publish_event(&signal);
                Event::data(&Halted,&e)
            }
        }
    "#,
    );
    let why=error("#[contractevent] struct Other{} #[contractimpl] impl Test { pub fn fire(e:Env){Other.publish(&e);} }");
    assert!(why.contains("Other"), "{why}");
}

#[test]
fn event_lifetimes_do_not_cross_into_the_record_or_the_ledger() {
    let body = r#"
        #[contracttype] struct Order { units:u32 }
        #[contractevent] struct Filled<'a,'b> { #[topic] seller:&'a Address, #[data] order:&'b Order }
        #[contractimpl] impl Test {
            pub fn post(e:Env, seller:&Address, order:&Order) -> u32
                requires_auth { seller }
                emits { Filled(seller,order) }
                ensures { result == order.units }
            {
                seller.require_auth();
                Filled { seller, order }.publish(&e);
                (*order).units
            }
        }
    "#;
    model(body);
    assert!(!rejected(&body.replace("== order.units", "!= order.units")).is_empty());
    assert!(!rejected(&body.replace("seller.require_auth();", "")).is_empty());
}

#[test]
fn borrowed_event_fields_are_captured_once_and_only_accept_shared_references() {
    let body = r#"
        #[contractevent(data_format="vec")]
        struct Seen<'a> { value:&'a u32 }
        #[contractimpl] impl Test {
            pub fn notify(e:Env, n:u32) emits { Seen(n) } {
                let event=Seen { value:&n };
                event.publish(&e);
            }
        }
    "#;
    model(body);
    let why = error(&body.replace("value:&n", "value:n"));
    assert!(why.contains("borrow the value"), "{why}");
    let why = error(&body.replace("value:&n", "value:&true"));
    assert!(why.contains("expected"), "{why}");
    for (definition, diagnostic) in [
        ("Bad<T>{value:T}", "lifetime parameters only"),
        ("Bad<'a,'a>{value:&'a u32}", "distinct, named"),
        ("Bad<'a: 'b>{value:&'a u32}", "undeclared lifetime"),
        (
            "Bad<'a> where 'b: 'a {value:&'a u32}",
            "undeclared lifetime",
        ),
        (
            "Bad<'a> where u32: Clone {value:&'a u32}",
            "only support lifetime bounds",
        ),
        ("Bad{value:&u32}", "named lifetime"),
        ("Bad<'a>{value:&'a mut u32}", "immutable values"),
        ("Bad<'a>{value:&'b u32}", "undeclared lifetime"),
        ("Bad<'a>{value:u32}", "unused lifetime"),
    ] {
        let why = error(&format!(
            "#[contractevent] struct {definition} #[contractimpl] impl Test{{pub fn run(){{}}}}"
        ));
        assert!(why.contains(diagnostic), "{definition}: {why}");
    }
}

#[test]
fn event_bound_order_and_mutual_outlives_relationships_preserve_values() {
    let body = r#"
        #[contractevent]
        struct Notice<'a: 'b, 'b> where 'b: 'a {
            #[topic] key:&'a u32, value:&'b u32
        }
        #[contractimpl] impl Test {
            pub fn post(e:Env,k:u32,n:u32) -> u32
                emits { Notice(k,n) }
                ensures { result == n }
            {
                let item:Notice<'_, '_> = Notice { key:&k, value:&n };
                item.publish(&e);
                *item.value
            }
        }"#;
    model(body);
    model(&body.replace("'b: 'a {", "'static: 'b {"));
    assert!(rejected(&body.replace("Notice(k,n)", "Notice(n,k)")).contains("emits"));
}

#[test]
fn only_promoted_values_can_supply_direct_and_transitive_static_fields() {
    let body = r#"
        const VERSION:u32 = 4;
        #[contractevent]
        struct Notice<'a: 'b, 'b> where 'b: 'static {
            #[topic] key:&'a u32, value:&'b i32, live:&'static bool
        }
        #[contractimpl] impl Test {
            pub fn post(e:Env,k:u32)
                emits { Notice(4u32,-7i32,true) }
            {
                Notice { key:&VERSION, value:&-7i32, live:&true }.publish(&e);
            }
        }"#;
    model(body);
    for replacement in ["&k", "&{ let _x=k; 4u32 }", "&{4u32}"] {
        let why = error(&body.replace("&VERSION", replacement));
        assert!(why.contains("'static reference"), "{replacement}: {why}");
    }
    // The bounds themselves are legal Rust. An invocation argument
    // cannot supply the corresponding long-lived reference.
    for declaration in [
        "Bad<'a: 'static>{value:&'a u32}",
        "Bad<'a> where 'a: 'static {value:&'a u32}",
        "Bad{value:&'static u32}",
    ] {
        let source = format!(
            "#[contractevent] struct {declaration} #[contractimpl] impl Test {{
                pub fn post(e:Env,n:u32) {{ Bad {{value:&n}}.publish(&e); }}
            }}"
        );
        assert!(
            error(&source).contains("'static reference"),
            "{declaration}"
        );
    }
}

#[test]
fn borrowing_only_the_option_payload_preserves_event_values_and_effects() {
    let source = r#"
        #[contractevent] struct Grant<'a> {
            #[topic] version:Option<&'a u32>,
            spender:core::option::Option<&'a Address>,
        }
        fn post<'a>(e:&Env,item:&Grant<'a>) { item.publish(e); }
        #[contractimpl] impl Test {
            pub fn notify(e:Env, to:&Address, n:u32) -> u32
                emits { Grant(Some(n),None), Grant(None,Some(to)) }
                ensures { result == 1 }
            {
                let mut calls=0u32;
                Grant {spender:None,version:Some(&{calls+=1;n})}.publish(&e);
                let next:Grant<'_>=Grant {version:Option::None,spender:Option::Some(to)};
                post(&e,&next);
                calls
            }
        }"#;
    model(source);
    assert!(
        rejected(&source.replace("Grant(None,Some(to))", "Grant(None,None)")).contains("emits")
    );
    assert!(rejected(&source.replace("result == 1", "result == 2")).contains("ensures"));
}

#[test]
fn an_optional_event_reference_is_borrowed_only_after_selecting_some() {
    let body = r#"
        #[contractevent] struct Measure<'a> { units: Option<&'a u32> }
        #[contractimpl] impl Test {
            pub fn read(n:u32) -> u32 reads {} ensures { result == n } {
                let item=Measure { units:Some(&n) };
                *item.units.unwrap()
            }
        }"#;
    model(body);
    let inline = body
        .replace("let item=Measure { units:Some(&n) };", "")
        .replace(
            "*item.units.unwrap()",
            "*(Measure::<'_> {units:Some(&n)}).units.expect(\"present\")",
        );
    model(&inline);
    assert!(rejected(&inline.replace("result == n", "result != n")).contains("ensures"));
    assert!(!error(&body.replace("*item.units.unwrap()", "*item.units")).is_empty());
    let wrong = body.replace("&'a u32", "&'a Val");
    assert!(error(&wrong).contains("expected &Val"));
}

#[test]
fn absent_borrowed_payloads_satisfy_static_but_present_ones_need_promotion() {
    let source = r#"
        const CODE:u32=7;
        #[contractevent] struct Stamp<'a:'b,'b> {
            #[topic] key:Option<&'a u32>, value:Option<&'b u32>, open:Option<&'static bool>
        }
        #[contractimpl] impl Test {
            pub fn send(e:Env, n:u32, yes:bool, saved:Option<u32>) {
                let item:Stamp<'_,'static>=Stamp {
                    key:if yes {None} else {Some(&CODE)}, value:Some(&2u32), open:Some(&true)
                };
                item.publish(&e);
            }
        }"#;
    compile_unverified(&crate::contract(source)).unwrap();
    let inferred = source.replace("item:Stamp<'_,'static>", "item");
    let ufcs = inferred.replace(
        "item.publish(&e)",
        "<Stamp<'_,'static> as Event>::publish(&item,&e)",
    );
    let literal = inferred.replace("item=Stamp {", "item=Stamp::<'_,'static> {");
    compile_unverified(&crate::contract(&ufcs)).unwrap();
    compile_unverified(&crate::contract(&literal)).unwrap();
    assert!(
        error(&literal.replace("Stamp::<'_,'static>", "Stamp::<'_>"))
            .contains("lifetime arguments")
    );
    compile_unverified(&crate::contract(
        &inferred
            .replace("Some(&CODE)", "Some(&n)")
            .replace("Some(&2u32)", "saved.as_ref()"),
    ))
    .unwrap();
    for body in [source, &ufcs, &literal] {
        for (original, invalid) in [
            ("&CODE", "&n"),
            ("&2u32", "&n"),
            ("&true", "&yes"),
            ("Some(&2u32)", "saved.as_ref()"),
        ] {
            let why = error(&body.replace(original, invalid));
            assert!(why.contains("'static reference"), "{invalid}: {why}");
        }
    }
    for invalid in [
        "Some(n)",
        "Some(&mut n)",
        "saved",
        "&saved",
        "if yes {None} else {Some(n)}",
    ] {
        let why = error(&inferred.replace("Some(&2u32)", invalid));
        assert!(why.contains("borrow the value"), "{invalid}: {why}");
    }
    assert!(error(&inferred.replace("&2u32", "&true")).contains("expected"));
    assert!(error(&inferred.replace("Some(&2u32)", "Some()")).contains("expects 1"));
}

#[test]
fn optional_event_payloads_require_an_immutable_declared_sdk_borrow() {
    for (declaration, expected) in [
        ("Bad{field:Option<&u32>}", "named lifetime"),
        ("Bad<'a>{field:Option<&'a mut Address>}", "immutable values"),
        ("Bad<'a>{field:Option<&'b u32>}", "undeclared lifetime"),
        (
            "Bad<'a>{field:Option<&'a Result<u32,Error>>}",
            "converts to Val",
        ),
        ("Bad{field:Option}", "Option"),
    ] {
        let why = error(&format!(
            "#[contractevent] struct {declaration} #[contractimpl] impl Test {{ pub fn run() {{}} }}"
        ));
        assert!(why.contains(expected), "{declaration}: {why}");
    }
}

#[test]
fn captured_event_fields_retain_local_discriminants_and_shared_records() {
    let body = r#"
        #[contracttype] struct Label { note:Option<Val> }
        #[contractevent] struct Seen<'a> {
            #[topic] mark:&'a Option<Val>,
            note:Option<Val>,
            reply:Result<Val,Error>,
            label:&'a Label,
            prior: Option<Result<Val,Error>>,
            review: Result<Option<Val>,Error>,
        }
        fn intact<'a>(item:&Seen<'a>)->bool {
            item.mark.is_some() && item.note.is_some()
                && item.reply.is_ok() && item.label.note.is_some()
                && matches!(item.prior,Some(Ok(_))) && matches!(item.review,Ok(Some(_)))
        }
        #[contractimpl] impl Test {
            pub fn local(e:Env)->bool reads {} ensures { result } {
                let note:Option<Val>=Some(Val::from_void().to_val());
                let label=Label{note};
                let event=Seen {
                    mark:&note, note,
                    reply:Ok(Error::from_contract_error(7).to_val()),
                    label:&label,
                    prior:Some(Ok(Val::from_void().to_val())),
                    review:Ok(note),
                };
                intact(&event)
            }
        }"#;
    model(body);
    for (original, replacement) in [
        ("Some(Val::from_void().to_val())", "None"),
        ("prior:Some(Ok(Val::from_void().to_val()))", "prior:None"),
        ("review:Ok(note)", "review:Ok(None)"),
        (
            "Ok(Error::from_contract_error(7).to_val())",
            "Err(Error::from_contract_error(7))",
        ),
    ] {
        let why = rejected(&body.replace(original, replacement));
        assert!(why.contains("ensures"), "{why}");
    }
    let why = error(&body.replace("mark:&note", "mark:note"));
    assert!(why.contains("borrow the value"), "{why}");
    let why = error(&body.replace("label:&label", "label:&true"));
    assert!(why.contains("expected"), "{why}");
}

#[test]
fn tuple_positions_borrow_independently_for_the_declared_event_lifetime() {
    let source = r#"
        #[contractevent(data_format="single-value")]
        struct Trade<'a,'b> { lots:(&'a u32, (&'b u32, Option<&'a u32>), u32) }
        #[contractimpl] impl Test {
            pub fn post(e:Env, n:u32, m:u32) -> (u32,u32,u32,u32)
                emits { Trade((n,(7u32,Some(m)),3u32)) }
                ensures { result.0 == n && result.1 == 7 && result.2 == m && result.3 == 3 }
            {
                let item:Trade<'_, 'static>=Trade { lots:(&n,(&7u32,Some(&m)),3u32) };
                let (start, _, _) = item.lots;
                item.publish(&e);
                (*start, *item.lots.1.0, *item.lots.1.1.unwrap(), item.lots.2)
            }
        }"#;
    model(source);
    let reversed = source.replace("(n,(7u32,Some(m))", "(m,(7u32,Some(n))");
    assert!(rejected(&reversed).contains("emits"));
    assert!(rejected(&source.replace("result.2 == m", "result.2 != m")).contains("ensures"));
    assert!(error(&source.replace("Trade<'_, 'static>", "Trade<'static, '_>")).contains("lots.0"));
    for (bad, message) in [
        ("(n,(&7u32,Some(&m)),3u32)", "borrow the value"),
        ("(&n,(&m,Some(&m)),3u32)", "lots.1.0"),
        ("(&n,(&7u32,Some(m)),3u32)", "lots.1.1"),
        ("(&n,(&7u32,Some(&false)),3u32)", "expected &U32"),
        ("(&n,(&7u32,None),&m)", "owned value"),
        ("(&n,(&7u32,None))", "lots expects 3 arguments, got 2"),
        ("n", "expected a tuple"),
    ] {
        let why = error(&source.replace("(&n,(&7u32,Some(&m)),3u32)", bad));
        assert!(why.contains(message), "{bad}: {why}");
    }
}

#[test]
fn event_tuple_initializers_require_a_value_on_every_path() {
    let source = r#"
        #[contractevent(data_format="single-value")]
        struct Quote<'a> { pair: (&'a Address, u32) }
        #[contractimpl] impl Test {
            pub fn post(e:Env, owner:Address, units:u32) {
                Quote { pair: { (&owner, units) } }.publish(&e);
            }
        }"#;
    compile_unverified(&crate::contract(source)).unwrap();
    // A trailing semicolon makes the block return unit. A missing else
    // also leaves a path with no tuple, even for a constant condition.
    for invalid in [
        "{ (&owner, units); }",
        "if true { (&owner, units) }",
        "if false { (&owner, units); } else { (&owner, units) }",
        "if true { (&owner, units) } else { (&owner, units); }",
    ] {
        let why = error(&source.replace("{ (&owner, units) }", invalid));
        assert!(
            why.contains("expected a tuple with borrowed values for event field pair"),
            "{invalid}: {why}"
        );
    }
}

#[test]
fn absent_tuples_skip_all_borrows_and_static_constraints_follow_the_selected_leaf() {
    let source = r#"
        #[contractevent]
        struct Lot<'a, 'b>{ pair:Option<(&'a u32,&'b u32)> }
        #[contractimpl] impl Test {
            pub fn quote(n:u32) -> u32 reads {} ensures {result == n} {
                let item:Lot<'_, 'static>=Lot { pair:Some((&n,&4u32)) };
                *item.pair.expect("quoted").0
            }
        }"#;
    model(source);
    model(&source.replace(".expect(\"quoted\")", ".unwrap()"));
    let conditional = source
        .replace(
            "Some((&n,&4u32))",
            "if n == 0 { None } else { Some((&n,&4u32)) }",
        )
        .replace(
            "*item.pair.expect(\"quoted\").0",
            "if item.pair.is_some() { *item.pair.unwrap().0 } else { 0u32 }",
        );
    model(&conditional);
    for invalid in [
        "if n == 0 { None } else { Some((&n,&n)) }",
        "if n == 0 { Some((&n,&n)) } else { None }",
    ] {
        let why = error(&source.replace("Some((&n,&4u32))", invalid));
        assert!(why.contains("pair.1") && why.contains("'static"), "{why}");
    }
    let bounded = conditional.replace("Lot<'a, 'b>", "Lot<'a:'b, 'b>");
    assert!(error(&bounded).contains("pair.0"));
    assert!(error(&source.replace("Some((&n,&4u32))", "Some((n,&4u32))")).contains("borrow"));
}

#[test]
fn tuple_encoders_require_each_reference_to_convert_and_fit_the_event_spec() {
    for (declaration, message) in [
        ("Bad{items:(&u32,u32)}", "named lifetime"),
        (
            "Bad<'a>{items:(Option<&'a mut Address>,u32)}",
            "immutable values",
        ),
        (
            "Bad<'a>{items:Option<(&'a Address,&'x u32)>}",
            "undeclared lifetime",
        ),
        ("Bad<'a>{items:(&'a Reply,u32)}", "converts to Val"),
        ("Bad<'a>{items:(Option<&'a Reply>,u32)}", "converts to Val"),
        (
            "Bad<'a>{items:(&'a u32,u32,u32,u32,u32,u32,u32,u32,u32,u32,u32,u32,u32)}",
            "at most 12",
        ),
    ] {
        let why = error(&format!(
            "type Reply=Result<u32,Error>; #[contractevent] struct {declaration}
             #[contractimpl] impl Test {{ pub fn noop() {{}} }}"
        ));
        assert!(why.contains(message), "{declaration}: {why}");
    }
    assert!(!error(
        "#[contractevent] struct Bad{items:Option<3>} #[contractimpl] impl Test{pub fn noop(){}}"
    )
    .is_empty());
}

#[test]
fn event_serialization_keeps_the_declared_sdk_spec_for_tagged_fields() {
    let source = include_str!("../host/tests/values/wire/owned_handles.rt");
    let guest = compile_unverified(source).unwrap();
    let info = inspect_sdk_wasm(&guest.wasm).unwrap();
    let event_by_name = |name: &[u8]| {
        info.specification
            .iter()
            .find_map(|entry| match entry {
                ScSpecEntry::EventV0(e) if e.name.as_slice() == name => Some(e),
                _ => None,
            })
            .unwrap()
    };
    let swap = event_by_name(b"Swap");
    assert_eq!(
        swap.data_format,
        stellar_xdr::ScSpecEventDataFormat::SingleValue
    );
    assert_eq!(swap.params.len(), 2);
    assert_eq!(
        swap.params[0].location,
        ScSpecEventParamLocationV0::TopicList
    );
    assert_eq!(swap.params[1].location, ScSpecEventParamLocationV0::Data);
    let ScSpecTypeDef::Tuple(trade) = &swap.params[1].type_ else {
        panic!("expected a single tuple")
    };
    assert!(matches!(trade.value_types.as_slice(),
        [ScSpecTypeDef::Address,ScSpecTypeDef::Address,ScSpecTypeDef::I128,ScSpecTypeDef::Option(t)]
        if *t.value_type == ScSpecTypeDef::U32
    ));
    let offer = event_by_name(b"Offer");
    assert_eq!(offer.data_format, stellar_xdr::ScSpecEventDataFormat::Map);
    let ScSpecTypeDef::Option(details) = &offer.params[0].type_ else {
        panic!("expected an optional tuple")
    };
    assert!(
        matches!(details.value_type.as_ref(), ScSpecTypeDef::Tuple(t)
            if matches!(t.value_types.as_slice(), [ScSpecTypeDef::Address,ScSpecTypeDef::U32,ScSpecTypeDef::Option(v)]
                if *v.value_type == ScSpecTypeDef::Val)
        )
    );
    let event = info
        .specification
        .iter()
        .find_map(|entry| match entry {
            ScSpecEntry::EventV0(e) if e.name.as_slice() == b"Seen" => Some(e),
            _ => None,
        })
        .unwrap();
    assert_eq!(event.params.len(), 6);
    assert!(matches!(event.params[4].type_, ScSpecTypeDef::Option(_)));
    assert!(matches!(event.params[5].type_, ScSpecTypeDef::Result(_)));
    assert_eq!(
        event.params[0].location,
        ScSpecEventParamLocationV0::TopicList
    );
    assert!(matches!(event.params[0].type_, ScSpecTypeDef::Option(_)));
    assert_eq!(event.params[1].location, ScSpecEventParamLocationV0::Data);
    assert_eq!(event.params[0].type_, event.params[1].type_);
    assert!(matches!(event.params[2].type_, ScSpecTypeDef::Result(_)));
    assert!(
        matches!(&event.params[3].type_, ScSpecTypeDef::Udt(t) if t.name.as_slice() == b"Label")
    );
    let approval = info
        .specification
        .iter()
        .find_map(|entry| match entry {
            ScSpecEntry::EventV0(e) if e.name.as_slice() == b"Approval" => Some(e),
            _ => None,
        })
        .unwrap();
    assert_eq!(approval.params.len(), 4);
    for (i, inner) in [
        ScSpecTypeDef::U32,
        ScSpecTypeDef::Address,
        ScSpecTypeDef::U32,
        ScSpecTypeDef::Val,
    ]
    .iter()
    .enumerate()
    {
        let param = &approval.params[i];
        assert!(matches!(&param.type_, ScSpecTypeDef::Option(t) if t.value_type.as_ref() == inner));
        assert_eq!(
            param.location,
            if i == 0 {
                ScSpecEventParamLocationV0::TopicList
            } else {
                ScSpecEventParamLocationV0::Data
            }
        );
    }
}

#[test]
fn immutable_client_inputs_and_tagged_contract_records_lower_to_values() {
    model(
        r#"
        #[contracttype] struct Ticket { note:Option<Val> }
        #[contractclient(name="Desk")]
        pub trait API { fn verify<'a>(e:Env, n:&'a u32) -> bool; }
        #[contractimpl] impl Test {
            pub fn observe<'a>(ticket:&'a Ticket) -> bool
                reads {}
                ensures { result == ticket.note.is_some() }
            {
                (*ticket).note.is_some()
            }
            pub fn check(e:Env, desk:&Address, n:&u32) -> bool
                calls { Desk::new(&e,desk).verify(n) }
                ensures { result == response(0) }
            {
                Desk::new(&e,desk).verify(n)
            }
        }
        "#,
    );
    for (signature, expected) in [
        ("fn run<'a>(n:&'b u32)", "undeclared lifetime"),
        ("fn run<'a>(n:&'a mut u32)", "unsupported Soroban type"),
        ("fn run<'a>(n:&'a u32)->&'a u32", "unsupported Soroban type"),
        ("fn run<'a,T>(n:&'a T)", "concrete"),
    ] {
        let why = error(&format!(
            "#[contractimpl] impl Test{{pub {signature} {{}} }}"
        ));
        assert!(why.contains(expected), "{signature}: {why}");
    }
}

#[test]
fn prefix_counts_and_arity_follow_the_sdk_tuple_conversion() {
    for (topics, indexed, expected) in [
        ("[]", 13, None),
        (r#"["a","b"]"#, 11, None),
        ("[]", 14, Some("at most 13")),
        (r#"["a","b"]"#, 12, Some("at most 13")),
        (r#"["a","b","c"]"#, 1, Some("at most two prefix")),
    ] {
        let fields = (0..indexed)
            .map(|i| format!("#[topic] n{i}:u32,"))
            .collect::<String>();
        let body = format!(
            "#[contractevent(topics={topics})] struct Indexed{{{fields}}}
             #[contractimpl] impl Test{{pub fn check() reads {{}} {{}}}}"
        );
        if let Some(expected) = expected {
            let why = error(&body);
            assert!(why.contains(expected), "{topics}: {why}");
        } else {
            model(&body);
        }
    }
    let why = error("#[contract] struct Other(); #[contractimpl] impl Test{pub fn check(){}}");
    assert!(why.contains("unit struct"), "{why}");
}

#[test]
fn typed_event_locals_and_shared_projection_keep_the_original_fields() {
    let body = r#"
        #[contractevent(data_format="single-value")]
        struct Stock<'a> { #[topic] key:u32, units:&'a u32 }
        #[contractevent] struct Other { key:u32 }
        #[contractimpl] impl Test {
            pub fn put(e:Env,key:u32,units:u32) -> (u32,u32,u32)
                emits { Stock(key, units) }
                ensures { result.0 == key && result.1 == units && result.2 == 1 }
            {
                let mut calls=0u32;
                let item:Stock<'_>=Stock { units:&units, key:{calls+=1; key} };
                let view:&Stock<'_>=&item;
                view.publish(&e);
                ((*view).key, *view.units, calls)
            }
        }"#;
    model(body);
    assert!(rejected(&body.replace("result.2 == 1", "result.2 == 2")).contains("ensures"));
    for (from, to, why) in [
        ("item:Stock<'_>", "item:Other", "matching Other"),
        (
            "view:&Stock<'_>=&item",
            "view:Stock<'_>=&item",
            "matching Stock",
        ),
        (
            "view:&Stock<'_>=&item",
            "view:&Stock<'_>=item",
            "matching &Stock",
        ),
        ("(*view).key", "view.missing", "unknown Stock field"),
        (
            "view:&Stock<'_>",
            "view:&Stock<'_,'_>",
            "lifetime arguments",
        ),
    ] {
        let diagnostic = error(&body.replace(from, to));
        assert!(diagnostic.contains(why), "{to}: {diagnostic}");
    }
}

#[test]
fn private_event_inputs_capture_each_operand_in_caller_order() {
    let body = r#"
        #[contractevent(data_format="single-value")]
        struct Stock<'a> { #[topic] key:u32, units:&'a u32 }
        #[contractevent] struct Other { key:u32 }
        fn report<'a>(e:&Env, view:&'a Stock<'a>, seq:u32)->(u32,u32,u32) {
            e.events().publish_event(&*view);
            ((*view).key, *view.units, seq)
        }
        fn forward(e:&Env, item:Stock<'_>, seq:u32)->(u32,u32,u32) {
            report(e, &item, seq)
        }
        #[contractimpl] impl Test {
            pub fn put(e:Env)->(u32,u32,u32)
                emits { Stock(2,1) }
                ensures { result.0 == 2 && result.1 == 1 && result.2 == 3 }
            {
                let mut calls=0u32;
                forward(&e, Stock { units:&{calls+=1; calls}, key:{calls+=1; calls} }, {calls+=1; calls})
            }
        }"#;
    model(body);
    model(&body.replace("e.events().publish_event(&*view)", "(*view).publish(e)"));
    assert!(rejected(&body.replace("Stock(2,1)", "Stock(1,2)")).contains("emits"));
    for (from, to, why) in [
        (
            "report(e, &item",
            "report(e, item",
            "expected a borrowed Stock",
        ),
        (
            "forward(&e, Stock",
            "forward(&e, &Stock",
            "expected an owned Stock",
        ),
        (
            "view:&'a Stock<'a>",
            "view:&'a Other",
            "expected a borrowed Other",
        ),
        (
            "view:&'a Stock<'a>",
            "view:&'a mut Stock<'a>",
            "immutable &",
        ),
        (
            "view:&'a Stock<'a>",
            "view:&'a Stock<'z>",
            "undeclared lifetime",
        ),
        ("item:Stock<'_>", "item:Stock<'_, '_>", "lifetime arguments"),
        ("item:Stock<'_>", "item:Stock<'static>", "'static reference"),
        (
            "e.events().publish_event(&*view)",
            "(*view).publish(e); let moved=*view",
            "cannot move an event",
        ),
    ] {
        let why_actual = error(&body.replace(from, to));
        assert!(why_actual.contains(why), "{to}: {why_actual}");
    }
}

#[test]
fn event_parameters_preserve_static_constraints_and_shared_loans() {
    let body = r#"
        #[contractevent] struct Pair<'a:'b,'b> { first:&'a u32, second:&'b u32 }
        fn post(e:&Env, item:Pair<'_, 'static>) { item.publish(e); }
        #[contractimpl] impl Test {
            pub fn run(e:Env, n:u32) emits { Pair(1,2) } {
                let pair=Pair {first:&1u32, second:&2u32};
                post(&e, pair);
            }
        }"#;
    model(body);
    for field in ["&1u32", "&2u32"] {
        assert!(error(&body.replace(field, "&n")).contains("'static reference"));
    }
    let alias = body
        .replace("item:Pair", "other:&Pair<'_, '_>, item:Pair")
        .replace("post(&e, pair)", "post(&e, &pair, pair)");
    assert!(error(&alias).contains("cannot move a borrowed event"));
    let direct = body.replace(
        "post(&e, pair)",
        "(&Pair {first:&1u32, second:&2u32}).publish(&e)",
    );
    model(&direct);
}

#[test]
fn direct_event_projection_keeps_the_other_initializers() {
    model(
        r#"
        #[contractevent]
        struct Pair { a:u32, b:u32 }
        #[contractimpl] impl Test {
            pub fn pick(n:u32) -> (u32,u32)
                reads {}
                ensures { result.0 == n && result.1 == 2 }
            {
                let mut visits = 0u32;
                let first = Pair { b:{visits+=1; n}, a:{visits+=1; n} }.a;
                (first, visits)
            }
        }"#,
    );
}

#[test]
fn ufcs_and_method_syntax_have_identical_publication_and_observation_code() {
    let src = r#"
        use soroban_sdk::events::Event as Notice;
        #[contractevent(data_format="single-value")]
        struct Ping { #[topic] id:u32, amount:u32 }
        #[contractimpl] impl Test {
            pub fn send(e:Env, id:u32, amount:u32) -> (Vec<Val>, Val)
                emits { Ping(id, amount) }
            {
                let p=Ping { id, amount };
                p.publish(&e);
                (p.topics(&e), p.data(&e))
            }
        }
    "#;
    let expected = compile_unverified(&crate::contract(src)).unwrap().wasm;
    for owner in [
        "Ping",
        "Event",
        "Notice",
        "<Ping>",
        "<Ping as Event>",
        "<Ping as soroban_sdk::events::Event>",
    ] {
        let mut alternate = src.to_owned();
        for method in ["publish", "topics", "data"] {
            alternate = alternate.replace(
                &format!("p.{method}(&e)"),
                &format!("{owner}::{method}(&p,&e)"),
            );
        }
        let code =
            compile(&crate::contract(&alternate), true).unwrap_or_else(|e| panic!("{owner}: {e}"));
        verify(&code.wasm, &code.checks.unwrap().contracts, None).unwrap();
        assert_eq!(code.wasm, expected, "{owner}");
    }
    let guest = include_str!("../parity/eventmaps/contract.rt");
    let raw = compile_unverified(&crate::plain(include_str!(
        "../parity/eventmaps/contract.rt"
    )))
    .unwrap();
    let dot = guest
        .replace("DefaultMap::publish(&event, &env)", "event.publish(&env)")
        .replace(
            "<DefaultMap as Event>::data(&event, &env)",
            "event.data(&env)",
        )
        .replace(
            "<DenseMap as Event>::publish(&event, &env)",
            "event.publish(&env)",
        )
        .replace("DenseMap::data(&event, &env)", "event.data(&env)")
        .replace(
            "<Fill<'_> as Event>::publish(&event, &env)",
            "event.publish(&env)",
        )
        .replace("Reset::publish(&Reset, &env)", "Reset.publish(&env)");
    assert_ne!(dot, guest);
    assert_eq!(raw.wasm, compile_unverified(&dot).unwrap().wasm);
}

#[test]
fn event_ufcs_evaluates_fields_once_even_when_a_handle_is_reused_or_a_field_is_not_read() {
    let source = r#"
        #[contractevent(data_format="single-value")]
        struct Ping { #[topic] id:u32, amount:u32 }
        #[contractimpl] impl Test {
            pub fn publish(e:Env)->u32
                emits { Ping(2,1), Ping(2,1), Ping(5,6) }
                ensures { result==8 }
            {
                let mut n=0u32;
                let p=Ping { amount:{n+=1;n}, id:{n+=1;n} };
                let borrowed=&p;
                let alias=borrowed;
                Ping::publish(borrowed, &e);
                <Ping as Event>::publish(alias, &e);
                let t=&Ping { id:{n+=1;n}, amount:{n+=1;n} };
                let _=Event::topics(t, &e);
                let _=Ping::data(t, &e);
                <Ping as Event>::publish(&Ping { id:{n+=1;n}, amount:{n+=1;n} }, &e);
                let _=Ping::topics(&Ping { id:8, amount:{n+=1;n} }, &e);
                let _=<Ping as Event>::data(&Ping { id:{n+=1;n}, amount:9 }, &e);
                n
            }
        }
    "#;
    model(source);
    assert!(rejected(&source.replace("result==8", "result==7")).contains("ensures"));
    assert!(
        rejected(&source.replace("Ping(2,1), Ping(2,1)", "Ping(1,2), Ping(2,1)")).contains("emits")
    );
}

#[test]
fn event_ufcs_rejects_incompatible_owners_receivers_and_arguments() {
    let src = r#"
        #[contractevent] struct Ping { id:u32 }
        #[contractevent] struct Pong { id:u32 }
        #[contractevent] struct Message<'a> { id:&'a u32 }
        #[contractimpl] impl Test {
            pub fn send(e:Env, n:u32) {
                let p=Ping{id:n};
                let other=Pong{id:n};
                let borrowed=&other;
                let msg=Message{id:&n};
                CALL;
            }
        }
    "#;
    for valid in [
        "Ping::publish(&p,&e)",
        "<Message as Event>::publish(&msg,&e)",
        "Message::<'_>::publish(&msg,&e)",
        "<Message<'_> as Event>::publish(&msg,&e)",
        "<Ping as Event>::data((&p),&e)",
    ] {
        compile_unverified(&crate::contract(&src.replace("CALL", valid))).unwrap();
    }
    for (call, why) in [
        ("Ping::publish(&other,&e)", "expected event Ping, got Pong"),
        (
            "<Ping as Event>::topics(borrowed,&e)",
            "expected event Ping, got Pong",
        ),
        (
            "Ping::data(&Pong{id:n},&e)",
            "expected event Ping, got Pong",
        ),
        ("Event::publish(p,&e)", "borrow the Ping"),
        ("Ping::publish(p,&e)", "borrow the Ping"),
        ("<Ping as Event>::publish(Ping{id:n},&e)", "borrow the Ping"),
        ("Ping::publish(&mut p,&e)", "expected an event"),
        ("Event::publish(&*n,&e)", "expected a shared event"),
        ("(*p).publish(&e)", "expected a shared event"),
        ("Ping::publish(&n,&e)", "expected an event"),
        ("Ping::publish(&p,&n)", "Env"),
        ("Ping::publish(&Ping{id:n},&n)", "Env"),
        ("Ping::publish(&Ping{id:n})", "expects 2"),
        ("<Ping as Event>::topics(&p)", "expects 2"),
        ("Ping::data(&p,&e,&n)", "expects 2"),
        ("Ping::publish::<u32>(&p,&e)", "no generic"),
        ("<Ping as Event<u32>>::publish(&p,&e)", "no generic"),
        (
            "<Message<'_,'_> as Event>::publish(&msg,&e)",
            "lifetime arguments",
        ),
        ("<Ping<u32> as Event>::publish(&p,&e)", "lifetime arguments"),
        (
            "<Unknown as Event>::publish(&p,&e)",
            "unknown event Unknown",
        ),
        ("<&Ping as Event>::publish(&p,&e)", "concrete event owner"),
        (
            "<unknown::Ping as Event>::publish(&p,&e)",
            "concrete event owner",
        ),
        ("<Ping as Other>::publish(&p,&e)", "expected a name"),
    ] {
        let msg = error(&src.replace("CALL", call));
        assert!(msg.contains(why), "{call}: {msg}");
    }
}

#[test]
fn positional_event_shorthand_preserves_rattle_arguments() {
    let source = r#"#![dialect(Rust)]
        #[contractevent] struct Ping { id:u32, n:u32 }
        #[contract] pub fn send(id:u32) emits { Ping(id, 2) } { Ping::publish(id,2); }
    "#;
    let compiled = compile(source, true).unwrap();
    verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None).unwrap();
    assert_eq!(
        compiled.wasm,
        compile_unverified(&source.replace("Ping::publish", "Ping::emit"))
            .unwrap()
            .wasm
    );
}
