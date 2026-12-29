//! Boxing Result<Val, E> forwards the word, even when Ok itself
//! contains an Error. A second decode still checks the declared codes.
use crate::{model, rejected};

fn probe(value: &str, claim: &str) -> String {
    format!(
        r#"
        use soroban_sdk::xdr::{{ScErrorType, ScErrorCode}};
        #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
        pub enum PriceError {{ Expired = 3 }}
        type Reply = Result<Val, PriceError>;
        #[contractimpl] impl Test {{
            pub fn probe(e:Env, raw:Val)->bool
                reads {{}} ensures {{ {claim} }}
            {{
                let local: Reply = Ok({value});
                let encoded: Val = local.into_val(&e);
                let decoded: Result<Reply,Error> = encoded.try_into_val(&e);
                decoded.is_ok()
            }}
        }}
    "#
    )
}

#[test]
fn a_fallible_read_is_not_the_inverse_of_boxing_an_arbitrary_ok_payload() {
    for value in [
        "raw",
        "Error::from_contract_error(99).to_val()",
        "Error::from_type_and_code(ScErrorType::Value, ScErrorCode::MissingValue).to_val()",
    ] {
        let failed = rejected(&probe(value, "result"));
        assert!(failed.contains("ensures"), "{value}: {failed}");
    }
}

#[test]
fn a_typed_reply_rechecks_the_error_category_and_complete_code() {
    for value in [
        "Error::from_contract_error(3).to_val()",
        "Val::from_u32(99).to_val()",
        "Val::from_void().to_val()",
    ] {
        model(&probe(value, "result"));
    }
    for value in [
        "Error::from_contract_error(99).to_val()",
        "Error::from_type_and_code(ScErrorType::Value, ScErrorCode::MissingValue).to_val()",
    ] {
        model(&probe(value, "!result"));
    }
}

#[test]
fn reentry_checks_every_contract_code_and_every_non_contract_tag() {
    // Contract/3 and Value/3 have the same high code. The category
    // differs in bits 8..31 of the wire word.
    let condition =
        "result == (raw.get_payload() % 256u64 != 3u64 || raw.get_payload() == 12884901891u64)";
    model(&probe("raw", condition));
    let mistaken = condition.replace("12884901891u64", "12884903939u64");
    assert!(rejected(&probe("raw", &mistaken)).contains("ensures"));
}

#[test]
fn direct_reply_decode_keeps_the_rejected_error_including_its_category() {
    let body = probe("raw", "result")
        .replace("let local: Reply = Ok(raw);", "")
        .replace("local.into_val(&e)", "raw")
        .replace(
            "decoded.is_ok()",
            r#"match decoded {
            Ok(_) => true,
            Err(err) => err.to_val().get_payload() == raw.get_payload(),
        }"#,
        );
    model(&body);
    let wrong = body.replace(
        "err.to_val()",
        "Error::from_contract_error(err.get_code()).to_val()",
    );
    assert!(rejected(&wrong).contains("ensures"));
}

#[test]
fn conditional_reply_preserves_the_failure_word() {
    let source = r#"
        #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
        pub enum PriceError { Expired = 3, Max = 4294967295 }
        type Reply = Result<Val, PriceError>;
        #[contractimpl] impl Test {
            pub fn probe(e:Env, code:u32, overwrite:bool)->(bool,u32)
                reads {}
                ensures { result.0 == (!overwrite || code == 3 || code == 4294967295) }
                ensures { result.0 || result.1 == code }
            {
                let mut local: Reply = Err(PriceError::Expired);
                if overwrite { local = Ok(Error::from_contract_error(code).to_val()); }
                let encoded: Val = local.into_val(&e);
                let decoded: Result<Reply,Error> = encoded.try_into_val(&e);
                match decoded {
                    Ok(_) => (true,0u32),
                    Err(err) => (false,err.get_code()),
                }
            }
        }
    "#;
    model(source);
    for claim in ["result.0", "result.1 == 0"] {
        let wrong = source.replace("result.0 || result.1 == code", claim);
        assert!(rejected(&wrong).contains("ensures"));
    }
}

#[test]
fn conditional_storage_read_reclassifies_the_immediate_tag() {
    let source = r#"
        #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
        pub enum PriceError { Expired = 3 }
        type Reply = Result<Val, PriceError>;
        #[contractimpl] impl Test {
            pub fn probe(e:Env, overwrite:bool)->bool
                reads { instance[7u32] } modifies { instance[7u32] }
                ensures { result == !overwrite }
            {
                let store = e.storage().instance();
                store.set(&7u32, &Val::from_u32(3).to_val());
                if overwrite {
                    store.set(&7u32, &Error::from_contract_error(99).to_val());
                }
                let raw: Val = store.get(&7u32).unwrap();
                let local: Reply = Ok(raw);
                let encoded: Val = local.into_val(&e);
                let decoded: Result<Reply,Error> = encoded.try_into_val(&e);
                decoded.is_ok()
            }
        }
    "#;
    model(source);
    assert!(rejected(&source.replace("result == !overwrite", "result")).contains("ensures"));
}

fn optional_probe(value: &str, claim: &str) -> String {
    probe(&format!("Some({value})"), claim)
        .replace("Result<Val, PriceError>", "Result<Option<Val>, PriceError>")
}

#[test]
fn a_reply_with_an_optional_word_still_rejects_undeclared_errors() {
    model(&optional_probe(
        "Error::from_contract_error(3).to_val()",
        "result",
    ));
    model(&optional_probe(
        "Error::from_contract_error(99).to_val()",
        "!result",
    ));
    model(&optional_probe(
        "raw",
        "result == (raw.get_payload() % 256u64 != 3u64 || raw.get_payload() == 12884901891u64)",
    ));
    assert!(rejected(&optional_probe("raw", "result")).contains("ensures"));
}

#[test]
fn quote_models_local_selection_and_both_sparse_discriminants() {
    let contract = include_str!("../parity/presence/contract.rt");
    let check = |source: &str| {
        let compiled = rattle_soroban::compile_function(source, "quote").unwrap();
        let checks = compiled.checks.unwrap();
        rattle_soroban::verifier::verify(&compiled.wasm, &checks.contracts, None)
    };
    check(contract).unwrap();
    for bad in [
        "result.1 < 3",
        "(result.1 == 0) == !submit",
        "result.1 != 2",
        "result.1 != 3 || result.2 == 0",
    ] {
        let err = check(&contract.replace("result.1 <= 3", bad)).unwrap_err();
        assert!(err.to_string().contains("ensures"), "{err}");
    }
}

#[test]
fn stored_replies_and_forwarded_keys_hold_in_the_paired_module() {
    let source = include_str!("../parity/presence/contract.rt");
    for (name, old, bad) in [
        ("accept", "12884901891u64", "12884903939u64"),
        ("forward", "saved == Some(amount)", "saved == Some(0u32)"),
    ] {
        let verify = |body: &str| {
            let compiled = rattle_soroban::compile_function(body, name).unwrap();
            rattle_soroban::verifier::verify(
                &compiled.wasm,
                &compiled.checks.unwrap().contracts,
                None,
            )
        };
        verify(source).unwrap();
        assert!(verify(&source.replace(old, bad))
            .unwrap_err()
            .to_string()
            .contains("ensures"));
    }
}

#[test]
fn optional_replies_support_named_and_inferred_directional_traits() {
    let source = r#"
        #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
        pub enum PriceError { Expired = 3 }
        type Reply = Result<Option<Val>, PriceError>;
        #[contractimpl] impl Test {
            pub fn probe(e:Env, submit:bool)->(bool,bool,bool)
                reads {}
                ensures { result.0 == submit }
                ensures { result.1 }
                ensures { result.2 }
            {
                let requested: Reply = if submit {Ok(Some(Val::from_void().to_val()))} else {Ok(None)};
                let present = matches!(requested, Ok(Some(_)));
                let encoded:Result<Val, Error> = requested.try_into_val(&e);
                let raw = encoded.unwrap();
                let decoded = Reply::from_val(&e,&raw);
                (present, raw.is_void(), matches!(decoded, Ok(None)))
            }
        }
    "#;
    model(source);
    model(&source.replace(
        "Reply::from_val(&e,&raw)",
        "Reply::try_from_val(&e,&raw).unwrap()",
    ));
    model(&source.replace(
        "Reply::from_val(&e,&raw)",
        "<Reply as TryFromVal<Env, Val>>::try_from_val(&e,&raw).unwrap()",
    ));
    assert!(
        rejected(&source.replace("ensures { result.2 }", "ensures { !result.2 }"))
            .contains("ensures")
    );
}

#[test]
fn sdk_error_accepts_every_category_even_with_an_optional_word() {
    let body = optional_probe("raw", "result").replace(
        "Result<Option<Val>, PriceError>",
        "Result<Option<Val>, Error>",
    );
    model(&body);
    model(&body.replace("local.into_val(&e)", "raw"));
    let test = body
        .replace("decoded.is_ok()", "matches!(decoded,Ok(Err(_)))")
        .replace(
            "ensures { result }",
            "ensures { result == (raw.get_payload() % 256u64 == 3u64) }",
        );
    model(&test);
    model(&test.replace("local.into_val(&e)", "raw"));
    assert!(rejected(&test.replace("== 3u64", "== 0u64")).contains("ensures"));
}

fn envelope(word: &str, stored: bool, claim: &str) -> String {
    let (frame, read) = if stored {
        (
            "reads { instance[5u32] } modifies { instance[5u32] }",
            r#"
        let s=e.storage().instance();
        s.set(&5u32,&raw);
        let input:Val=s.get(&5u32).unwrap();"#,
        )
    } else {
        ("reads {}", "let input=raw;")
    };
    format!(
        r#"
        use soroban_sdk::xdr::{{ScErrorType, ScErrorCode}};
        #[contracterror] #[derive(Copy,Clone)] #[repr(u32)]
        pub enum PriceError {{ Expired = 3 }}
        #[contracttype] pub struct Envelope {{ pub reply: Result<Val,PriceError> }}
        #[contractimpl] impl Test {{
            pub fn accept(e:Env, raw:Val)->bool
            {frame}
            ensures {{ {claim} }}
            {{
                let ticket=Envelope{{reply: Ok({word})}};
                let raw:Val=ticket.into_val(&e);
                {read}
                Envelope::try_from_val(&e,&input).is_ok()
            }}
        }}
    "#
    )
}

#[test]
fn a_boxed_record_can_contain_an_undeclared_reply_word() {
    for stored in [false, true] {
        for word in [
            "Error::from_contract_error(99).to_val()",
            "Error::from_type_and_code(ScErrorType::Value, ScErrorCode::MissingValue).to_val()",
        ] {
            assert!(rejected(&envelope(word, stored, "result")).contains("ensures"));
            model(&envelope(word, stored, "!result"));
        }
        for word in [
            "Error::from_contract_error(3).to_val()",
            "Val::from_void().to_val()",
        ] {
            model(&envelope(word, stored, "result"));
        }
        model(&envelope(
            "raw",
            stored,
            "result == (raw.get_payload() % 256u64 != 3u64 || raw.get_payload() == 12884901891u64)",
        ));
        let declared =
            envelope("raw", stored, "result").replace("Ok(raw)", "Err(PriceError::Expired)");
        model(&declared);
    }
}

#[test]
fn a_missing_nested_record_never_checks_the_unselected_reply() {
    let source = envelope(
        "Error::from_contract_error(99).to_val()",
        true,
        "result == !present",
    )
    .replace(
        "#[contractimpl]",
        "#[contracttype] pub struct Parcel {pub item:Option<Envelope>} #[contractimpl]",
    )
    .replace("raw:Val)->bool", "raw:Val,present:bool)->bool")
    .replace(
        "let raw:Val=ticket.into_val",
        r#"
            let parcel=Parcel{item:if present {Some(ticket)}else{None}};
            let raw:Val=parcel.into_val"#,
    )
    .replace("Envelope::try_from_val", "Parcel::try_from_val");
    model(&source);
    for claim in ["result", "!result", "result == present"] {
        let bad = source.replace("result == !present", claim);
        assert!(rejected(&bad).contains("ensures"));
    }
}

#[test]
fn an_outer_enum_checks_only_the_selected_payload() {
    let source = envelope(
        "Error::from_contract_error(99).to_val()",
        false,
        "result == !present",
    )
    .replace(
        "#[contractimpl]",
        "#[contracttype] pub enum Parcel {Offer(Envelope),Missing} #[contractimpl]",
    )
    .replace("raw:Val)->bool", "raw:Val,present:bool)->bool")
    .replace(
        "let raw:Val=ticket.into_val",
        r#"
            let parcel=if present {Parcel::Offer(ticket)}else{Parcel::Missing};
            let raw:Val=parcel.into_val"#,
    )
    .replace("Envelope::try_from_val", "Parcel::try_from_val");
    model(&source);
    assert!(rejected(&source.replace("result == !present", "result")).contains("ensures"));
}

#[test]
fn a_tuple_struct_rechecks_its_second_field() {
    let source = envelope("Error::from_contract_error(99).to_val()", true, "!result")
        .replace(
            "#[contractimpl]",
            "#[contracttype] pub struct Parcel(pub bool, pub Envelope); #[contractimpl]",
        )
        .replace(
            "let raw:Val=ticket.into_val",
            "let raw:Val=Parcel(true,ticket).into_val",
        )
        .replace("Envelope::try_from_val", "Parcel::try_from_val");
    model(&source);
    let fixed = source.replace("from_contract_error(99)", "from_contract_error(3)");
    assert!(rejected(&fixed).contains("ensures"));
    model(&fixed.replace("!result", "result"));
}

#[test]
fn a_forwarded_word_names_the_same_ledger_key() {
    let source = r#"
        #[contracterror] #[derive(Copy,Clone)] #[repr(u32)]
        pub enum PriceError { Expired = 3 }
        #[contractimpl] impl Test {
            pub fn forward(e:Env, raw:Val)->u32
            reads { instance[raw] } modifies { instance[raw] }
            ensures { result == 9 }
            {
                let reply:Result<Val,PriceError> = Ok(raw);
                let forwarded:Val = reply.into_val(&e);
                let s=e.storage().instance();
                s.set(&raw,&9u32);
                s.get(&forwarded).unwrap_or(0u32)
            }
        }
    "#;
    model(source);
    assert!(rejected(&source.replace("result == 9", "result == 8")).contains("ensures"));
    for ty in ["Bytes", "u32"] {
        let typed = source
            .replace("raw:Val)->u32", &format!("key:{ty})->u32"))
            .replace("instance[raw]", "instance[key]")
            .replace("let reply:", "let raw:Val=key.into_val(&e); let reply:")
            .replace("s.set(&raw,", "s.set(&key,");
        model(&typed);
        let bad = typed
            .replace(
                "let reply:",
                "let alternate=Val::from_void().to_val(); let reply:",
            )
            .replace("Ok(raw)", "Ok(alternate)");
        let reason = rejected(&bad);
        assert!(
            reason.contains("reads") || reason.contains("ensures"),
            "{reason}"
        );
    }
}

#[test]
fn stored_keys_keep_ledger_identity_but_can_receive_fresh_handles() {
    let source = r#"
        #[contracterror] #[derive(Copy,Clone)] #[repr(u32)]
        pub enum PriceError { Expired = 3 }
        #[contractimpl] impl Test {
            pub fn saved(e:Env, raw:Val)->(u32,bool)
            reads { instance[raw], persistent[5u32] }
            modifies { instance[raw], persistent[5u32] }
            ensures { result.0 == 9 }
            ensures { result.1 || raw.is_object() }
            {
                let reply:Result<Val,PriceError> = Ok(raw);
                let forwarded:Val = reply.into_val(&e);
                let store=e.storage().persistent();
                store.set(&5u32,&forwarded);
                let restored:Val=store.get(&5u32).unwrap();
                let s=e.storage().instance();
                s.set(&raw,&9u32);
                let n=s.get(&restored).unwrap_or(0u32);
                (n,restored.get_payload()==raw.get_payload())
            }
        }
    "#;
    model(source);
    assert!(
        rejected(&source.replace("result.1 || raw.is_object()", "result.1")).contains("ensures")
    );
    assert!(rejected(&source.replace("result.0 == 9", "result.0 == 0")).contains("ensures"));
}
