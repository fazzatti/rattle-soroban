//! SDK generated clients inspect the spelling of their return type
//! before Rust aliases are resolved, while the Soroban ABI uses the
//! resolved type. Check both views through the public compiler.
use crate::{contract, error, model, rejected};
use rattle_soroban::{compile_unverified, interface};

const TYPED: &str = r#"
    #[contracterror] #[repr(u32)] enum Legacy { Removed = 7 }
    type Reply = Result<u32, Legacy>;
    #[contractclient(name="Remote")]
    pub trait Read { fn claim(e: Env) -> Reply; }
    #[contractimpl] impl Test {
        pub fn accepted(e:Env, a:Address) -> bool
            calls { Remote::new(&e, &a).try_claim() }
            ensures { result == response(0).is_err() }
        {
            matches!(Remote::new(&e, &a).try_claim(), Err(Ok(_)))
        }
    }"#;

#[test]
fn only_the_alias_uses_the_default_sdk_error_for_every_host_code() {
    model(TYPED);
    let literal = TYPED.replace("-> Reply;", "-> Result<u32,Legacy>;");
    let bad = rejected(&literal);
    assert!(bad.contains("Verification failed"), "{bad}");
    let inverse = TYPED.replace("Err(Ok(_))", "Err(Err(_))");
    let bad = rejected(&inverse);
    assert!(bad.contains("Verification failed"), "{bad}");
    // This function's body is identical, but only a literal Result
    // attempts conversion into Legacy before invoking the fallback.
    let wasm = |source: &str| compile_unverified(&contract(source)).unwrap().wasm;
    assert_ne!(wasm(TYPED), wasm(&literal));
    assert_eq!(
        wasm(&literal),
        wasm(&TYPED.replace("-> Reply;", "-> core::result::Result<u32,Legacy>;"))
    );
}

#[test]
fn a_successful_alias_call_has_one_more_result_layer_than_a_literal() {
    let source = r#"
        #[contracterror] #[repr(u32)] pub enum Legacy { Removed = 7 }
        type Answer<T> = Result<T, Legacy>;
        type Reply = Answer<u32>;
        #[contractclient(name="Remote")] pub trait Read {
            fn claim(e:Env)->Reply;
            fn version(e:Env)->Result<u32,Legacy>;
        }
        #[contractimpl] impl Test {
            pub fn poll(e:Env, a:Address)->(u32,u32)
                calls { Remote::new(&e,&a).claim(), Remote::new(&e,&a).version() }
                ensures { result.0 == response(0).unwrap_or(77) && result.1 == response(1) }
            {
                let c = Remote::new(&e,&a);
                (c.claim().unwrap_or(77), c.version())
            }
            pub fn nested(e:Env, a:Address)->u32
                calls { Remote::new(&e,&a).try_claim() }
            {
                match Remote::new(&e,&a).try_claim() {
                    Ok(Ok(Ok(n))) => n,
                    Err(Ok(err)) => err.get_code(),
                    _ => 77,
                }
            }
        }"#;
    model(source);
    let wrong = error(&source.replace("c.claim().unwrap_or(77)", "c.claim()"));
    assert!(wrong.contains("Result") && wrong.contains("U32"), "{wrong}");
    let wrong = error(&source.replace("c.version()", "c.version().unwrap_or(77)"));
    assert!(wrong.contains("unwrap_or"), "{wrong}");
    let wrong = error(&source.replace("claim(e:Env)->Reply", "claim(e:Env)->Result<u32,Legacy>"));
    assert!(
        wrong.contains("unwrap_or") || wrong.contains("pattern"),
        "{wrong}"
    );
}

#[test]
fn import_renames_and_trait_extensions_keep_the_original_spelling() {
    let source = r#"
        mod billing {
            use soroban_sdk::{contractclient, contracterror, Env};
            use core::result::Result as Returned;
            #[contracterror] #[repr(u32)] pub enum Legacy { Removed=7 }
            #[contractclient(name="Client")] pub trait Read {
                fn quote(e:&Env)->Result<u32,Legacy>;
            }
            #[contractclient(name="Client", impl_only=true)] pub trait Extra {
                fn r#match(e:&Env)->Returned<u32,Legacy>;
            }
        }
        use billing::Client;
        #[contractimpl] impl Test {
            pub fn poll(e:Env, a:Address)->u32
                calls { Client::new(&e,&a).r#match() }
                ensures { result == response(0).unwrap_or(9) }
            {
                Client::new(&e,&a).r#match().unwrap_or(9)
            }
        }"#;
    model(source);
    let msg = error(&source.replace("Returned<u32,Legacy>", "core::result::Result<u32,Legacy>"));
    assert!(msg.contains("unwrap_or"), "{msg}");
}

#[test]
fn contract_and_contracttrait_clients_keep_the_same_wire_schema_as_their_aliases() {
    let source = r#"
        #[contracterror] #[repr(u32)] pub enum Legacy { Removed = 7 }
        type Reply = Result<u32, Legacy>;
        #[contracttrait] pub trait History {
            fn prior(e:Env)->Reply;
            fn latest(e:Env)->Result<u32, Legacy>;
        }
        #[contractimpl] impl Test {
            pub fn claim(e:Env)->Reply
                reads {}
                ensures { result.is_ok() && result.unwrap() == 12 }
            { Ok(12) }
            pub fn quote(e:Env)->Result<u32, Legacy>
                reads {}
                ensures { result.is_ok() && result.unwrap() == 17 }
            { Ok(17) }
            pub fn poll(e:Env,a:Address)->(u32,u32,u32,u32)
                calls { TestClient::new(&e,&a).claim(), TestClient::new(&e,&a).quote(),
                        HistoryClient::new(&e,&a).prior(), HistoryClient::new(&e,&a).latest() }
                ensures { result.1 == response(1) && result.3 == response(3) }
            {
                let current = TestClient::new(&e,&a);
                let past = HistoryClient::new(&e,&a);
                (current.claim().unwrap_or(9),current.quote(),past.prior().unwrap_or(9),past.latest())
            }
        }"#;
    model(source);
    let module = compile_unverified(&contract(source)).unwrap();
    let schema = interface(&module.wasm, "Remote").unwrap().source;
    assert!(
        schema.contains("fn claim() -> Result<u32, Legacy>"),
        "{schema}"
    );
    assert!(
        schema.contains("fn quote() -> Result<u32, Legacy>"),
        "{schema}"
    );
}

#[test]
fn a_user_error_named_error_cannot_shadow_the_aliased_default() {
    let source = TYPED
        .replace("Legacy", "Error")
        .replace("-> bool", "-> u32")
        .replace("ensures { result == response(0).is_err() }", "")
        .replace(
            "matches!(Remote::new(&e, &a).try_claim(), Err(Ok(_)))",
            "match Remote::new(&e,&a).try_claim() { Err(Ok(code)) => code.get_code(), _ => 0 }",
        );
    model(&source);
    let msg = error(&source.replace("-> Reply;", "-> Result<u32,Error>;"));
    assert!(msg.contains("get_code"), "{msg}");
}

const CLASSIFIED: &str = r#"
    #[contractclient(name="Desk")]
    trait Pricing { fn price(e:Env, n:u32)->Result<u32,InvokeError>; }
    #[contractimpl] impl Test {
        pub fn price(e:Env,to:Address,n:u32)->u32
            calls { Desk::new(&e,&to).price(&n) }
            ensures { result == response(0) }
        {
            Desk::new(&e,&to).price(&n)
        }
        pub fn failed(e:Env,to:Address,n:u32)->bool
            calls { Desk::new(&e,&to).try_price(&n) }
            ensures { result == response(0).is_err() }
        {
            let desk = Desk::new(&e,&to);
            matches!(Desk::try_price(&desk,&n),Err(Ok(_)))
        }
    }"#;

#[test]
fn standalone_clients_distinguish_invocation_failure_from_a_bad_return_value() {
    model(CLASSIFIED);
    model(&CLASSIFIED.replace("InvokeError", "soroban_sdk::InvokeError"));
    for changed in [
        CLASSIFIED.replace("Err(Ok(_))", "Err(Err(_))"),
        CLASSIFIED.replace("Err(Ok(_))", "Ok(Err(_))"),
        CLASSIFIED.replace("Desk::try_price(&desk,&n)", "Desk::try_price(&desk,&0u32)"),
    ] {
        let msg = rejected(&changed);
        assert!(msg.contains("ensures") || msg.contains("call"), "{msg}");
    }
    // Even a *later* user declaration can hide the SDK name. Unknown
    // contract codes then go down the Err(Err(..)) channel instead.
    let shadowed =
        format!("{CLASSIFIED} #[contracterror] #[repr(u32)] enum InvokeError {{ Busy = 7 }}");
    let msg = rejected(&shadowed);
    assert!(msg.contains("ensures"), "{msg}");
}

#[test]
fn invocation_classification_is_only_a_generated_client_error_conversion() {
    for declaration in [
        "#[contractclient] trait Desk { fn price()->Result<u32,InvokeError>; }",
        "#[contractclient(name=\"Desk\")] trait Pricing { fn price()->Result<u32,Other>; }",
        "#[contractclient(name=\"Desk\")] #[contractargs(name=\"Params\")]
         trait Pricing { fn price()->Result<u32,InvokeError>; }",
        "#[contractclient(name=\"Desk\")] trait Pricing { fn price()->Reply; }
         type Reply = Result<u32,InvokeError>;",
        "#[contractimpl] impl Test { pub fn price()->Result<u32,InvokeError> { Ok(1) } }",
    ] {
        let msg = error(&format!(
            "{declaration} #[contractimpl] impl Test {{pub fn ok() {{}}}}"
        ));
        assert!(msg.contains("contract error type"), "{msg}");
    }
    let bad = error(&CLASSIFIED.replace("u32,InvokeError", "Missing,InvokeError"));
    assert!(bad.contains("unknown Soroban type Missing"), "{bad}");
    let bad = error(&CLASSIFIED.replace("Desk::try_price(&desk,&n)", "Desk::try_price(to,n)"));
    assert!(bad.contains("generated client"), "{bad}");
}

#[test]
fn named_clients_keep_local_sdk_error_conversions_on_the_calling_side() {
    for marker in ["Val", "ConversionError", "xdr::Error"] {
        let source = CLASSIFIED.replace("InvokeError", marker);
        model(&source);
        let bad = error(&source.replace("Desk::try_price(&desk,&n)", "Desk::try_price(to,n)"));
        assert!(bad.contains("generated client"), "{marker}: {bad}");
        // These are not contract error types and a renamed Result is
        // never unpacked by the client macro.
        for body in [
            format!("type Reply=Result<u32,{marker}>; #[contractclient(name=\"Desk\")] trait Prices {{fn cost()->Reply;}}"),
            format!("#[contractimpl] impl Test {{pub fn cost()->Result<u32,{marker}> {{Ok(1)}}}}"),
        ] {
            let bad = error(&format!(
                "{body} #[contractimpl] impl Test {{pub fn probe() {{}}}}"
            ));
            assert!(
                bad.contains("local") || bad.contains("contract error"),
                "{bad}"
            );
        }
    }
    // A local error and a fixed-width successful value can coexist.
    compile_unverified(&contract(&BYTE_CLIENT.replace("InvokeError", "xdr::Error"))).unwrap();
}

const READER: &str = r#"
    struct Digit(u32);
    impl TryFromVal<Env,Val> for Digit {
        type Error=ConversionError;
        fn try_from_val(e:&Env,v:&Val)->Result<Self,Self::Error> {
            let n=u32::try_from_val(e,v)?;
            if n < 10 { Ok(Self(n)) } else { Err(ConversionError) }
        }
    }
"#;

#[test]
fn a_client_reply_needs_only_the_decoder_and_keeps_its_type_private() {
    let source = format!(
        r#"{READER}
        #[contractclient(name="Desk")] trait Prices {{
            fn quote(e:Env)->Result<Digit,Error>;
            fn plain(e:Env)->Digit;
        }}
        #[contractimpl] impl Test {{
            pub fn called(e:Env,to:Address)->bool
                calls {{ Desk::new(&e,&to).try_quote() }}
                ensures {{ result == response(0).is_ok() }}
            {{
                Desk::new(&e,&to).try_quote().is_ok()
            }}
        }}"#
    );
    model(&source);
    let ordinary = format!(
        r#"{source}
        #[contractimpl] impl Test {{
            pub fn get(e:Env,to:Address)->u32 {{
                let d=Desk::new(&e,&to).plain();
                d.0
            }}
        }}"#
    );
    let wasm = compile_unverified(&contract(&ordinary)).unwrap().wasm;
    let schema = interface(&wasm, "Quotes").unwrap().source;
    assert!(
        schema.contains("fn called(") && !schema.contains("Digit"),
        "{schema}"
    );
    let bad = error(&source.replace("Desk::new(&e,&to).try_quote()", "Desk::try_quote(to)"));
    assert!(bad.contains("generated client"), "{bad}");
    let bad = error(&source.replace("Result<Digit,Error>", "Result<Digit,u32>"));
    assert!(bad.contains("contract error"), "{bad}");
    let bad = error(&format!(
        "{READER} #[contractimpl] impl Test {{pub fn plain()->Digit {{Digit(1)}}}}"
    ));
    assert!(bad.contains("local"), "{bad}");
}

#[test]
fn a_missing_or_wrong_direction_decoder_is_rejected_even_on_an_unused_client() {
    for implementation in [
        "",
        "impl IntoVal<Env,Val> for Digit { fn into_val(&self,e:&Env)->Val { self.0.into_val(e) } }",
        "impl FromVal<Env,Val> for Digit { fn from_val(_: &Env,_:&Val)->Self { Self(1) } }",
    ] {
        let bad = error(&format!(
            r#"
            struct Digit(u32);
            {implementation}
            #[contractclient(name="Desk")] trait Prices {{ fn quote()->Digit; }}
            #[contractimpl] impl Test {{pub fn probe() {{}}}}
            "#
        ));
        assert!(bad.contains("local"), "{implementation}: {bad}");
    }
}

const BYTE_CLIENT: &str = r#"
    type Word=[u8;4];
    #[contractclient(name="Store")]
    pub trait Header {
        fn read(e:Env, key:Word)->Word;
        fn fetch(e:Env, key:[u8;4])->Result<[u8;4],InvokeError>;
    }
    #[contractimpl] impl Test {
        pub fn width(e:Env,to:Address,key:BytesN<4>)->u32
            calls { Store::new(&e,&to).read(&key.to_array()) }
            ensures { result == 4 }
        {
            let data = key.to_array();
            let store = Store::new(&e, &to);
            let word = Store::read(&store, &data);
            word.len() as u32
        }
        pub fn reached(e:Env,to:Address)->bool
            calls { Store::new(&e,&to).try_fetch(&[1u8,2,3,4]) }
            ensures { result == response(0).is_ok() }
        {
            Store::new(&e,&to).try_fetch(&[1u8,2,3,4]).is_ok()
        }
    }"#;

#[test]
fn a_client_checks_the_byte_object_and_matches_its_exact_wire_arguments() {
    model(BYTE_CLIENT);
    for changed in [
        BYTE_CLIENT.replace("result == 4", "result == 3"),
        BYTE_CLIENT.replace("let data = key.to_array();", "let data = [4u8,3,2,1];"),
        BYTE_CLIENT.replace(
            "try_fetch(&[1u8,2,3,4]).is_ok()",
            "try_fetch(&[1u8,2,3,5]).is_ok()",
        ),
    ] {
        let msg = rejected(&changed);
        assert!(msg.contains("ensures") || msg.contains("call"), "{msg}");
    }
    let bad = error(&BYTE_CLIENT.replace("&data", "&[1u8,2,3]"));
    assert!(bad.contains("Array") || bad.contains("length"), "{bad}");
    let bad = error(&BYTE_CLIENT.replace("Store::read(&store, &data)", "Store::read(to, &data)"));
    assert!(bad.contains("generated client"), "{bad}");
}

#[test]
fn byte_arrays_are_local_to_direct_generated_client_arguments_and_replies() {
    for signature in [
        "fn read(x:[u32;4]);",
        "fn read()->[i8;4];",
        "fn read(x:Option<[i8;4]>);",
        "fn read(x:Result<[u16;4],Error>);",
        "fn read()->Vec<[u32;4]>;",
        "fn read(x:Map<[u8;4],Vec<[i8;4]>>);",
        "fn read()->(u32,[i8;4]);",
        "fn read()->Result<[u8;4],[u8;4]>;",
    ] {
        let msg = error(&format!(
            "#[contractclient(name=\"Store\")] trait Header {{ {signature} }}
             #[contractimpl] impl Test {{ pub fn valid() {{}} }}"
        ));
        assert!(msg.contains("fixed arrays are local"), "{msg}");
    }
    for decl in [
        "#[contractclient] trait Header { fn read()->[u8;4]; }",
        "#[contractclient(name=\"Store\")] #[contractargs(name=\"Args\")]
         trait Header { fn read(x:[u8;4]); }",
        "#[contractimpl] impl Test { pub fn read(x:[u8;4])->[u8;4] { x } }",
    ] {
        let msg = error(&format!(
            "{decl} #[contractimpl] impl Test {{ pub fn valid() {{}} }}"
        ));
        assert!(msg.contains("fixed arrays are local"), "{msg}");
    }
    // Even a method whose only local conversion is on input still
    // needs an SDK receiver. Address-first shorthand remains wire-only.
    let msg = error(
        r#"
        #[contractclient(name="Store")] trait Header { fn send(key:[u8;4]); }
        #[contractimpl] impl Test {
            pub fn forward(to:Address) { Store::send(to,&[1u8;4]); }
        }"#,
    );
    assert!(msg.contains("generated client"), "{msg}");
}

const BORROWED_CLIENT: &str = r#"
    #[contractclient(name="Archive")]
    pub trait Write {
        fn put(e: Env, label: &str, data: &[u8]) -> u32;
    }
    #[contractimpl] impl Test {
        pub fn send(e: Env, to: Address) -> u32
            calls { Archive::new(&e, &to).put("abc", b"123") }
            ensures { result == response(0) }
        {
            let archive = Archive::new(&e, &to);
            Archive::put(&archive, "abc", b"123")
        }
        pub fn check(e: Env, to: Address, key: BytesN<4>) -> bool
            calls { Archive::new(&e, &to).try_put("def", &key.to_array()) }
            ensures { result == response(0).is_ok() }
        {
            let data = key.to_array();
            Archive::new(&e, &to).try_put("def", &data).is_ok()
        }
    }"#;

#[test]
fn standalone_clients_serialize_borrowed_strings_and_byte_slices_in_argument_order() {
    model(BORROWED_CLIENT);
    for changed in [
        BORROWED_CLIENT.replace(r#"&archive, "abc""#, r#"&archive, "xyz""#),
        BORROWED_CLIENT.replace(r#"&archive, "abc", b"123""#, r#"&archive, "abc", b"124""#),
        BORROWED_CLIENT.replace("let data = key.to_array();", "let data = [1u8,2,3,4];"),
        BORROWED_CLIENT.replace(
            "result == response(0).is_ok()",
            "result == response(0).is_err()",
        ),
    ] {
        let bad = rejected(&changed);
        assert!(bad.contains("call") || bad.contains("ensures"), "{bad}");
    }
}

#[test]
fn borrowed_client_parameters_do_not_widen_sdk_values_or_contract_signatures() {
    for changed in [
        BORROWED_CLIENT.replace(
            r#"&archive, "abc""#,
            r#"&archive, String::from_str(&e, "abc")"#,
        ),
        BORROWED_CLIENT.replace(r#"&archive, "abc""#, r#"&archive, "abc"[..]"#),
        BORROWED_CLIENT.replace(r#"&archive, "abc""#, r#"&archive, b"abc""#),
        BORROWED_CLIENT.replace(r#""def", &data"#, r#""def", data"#),
        BORROWED_CLIENT.replace(r#""def", &data"#, r#""def", &key"#),
        BORROWED_CLIENT.replace(r#""def", &data"#, r#""def", &[1u32]"#),
        BORROWED_CLIENT.replace(r#""def", &data"#, r#""def", "123""#),
        BORROWED_CLIENT.replace("data: &[u8]", "data: &[u32]"),
        BORROWED_CLIENT.replace("label: &str", "label: &mut str"),
        BORROWED_CLIENT.replace("Archive::put(&archive,", "Archive::put(to,"),
        BORROWED_CLIENT.replace(
            "#[contractclient",
            r#"#[contractargs(name="Params")] #[contractclient"#,
        ),
    ] {
        assert!(!error(&changed).is_empty());
    }
    for ty in ["&str", "&[u8]"] {
        let msg = error(&format!(
            "#[contractimpl] impl Test {{ pub fn send(_data: {ty}) {{}} }}"
        ));
        assert!(!msg.is_empty(), "{ty}");
    }
}

const OPTIONAL_CLIENT: &str = r#"
    type Word = [u8;4];
    #[contractclient(name="Store")]
    pub trait Header {
        fn read(e:Env, key:u32)->Option<Word>;
        fn fetch(e:Env, key:u32)->Result<Option<Word>,InvokeError>;
    }
    #[contractimpl] impl Test {
        pub fn ready(e:Env, to:Address, key:u32)->bool
            calls { Store::new(&e,&to).read(&key) }
            ensures { result == response(0).is_some() }
        {
            Store::new(&e,&to).read(&key).is_some()
        }
        pub fn checked(e:Env, to:Address, key:u32)->bool
            calls { Store::new(&e,&to).try_fetch(&key) }
            ensures { result == response(0).is_ok() }
        {
            Store::new(&e,&to).try_fetch(&key).is_ok()
        }
        pub fn dynamic(e:Env, to:Address, name:Symbol, args:Vec<Val>)->u32
            calls { e.invoke_contract::<Option<Word>>(&to,&name,args) }
            ensures { result == if response(0).is_some() { 4u32 } else { 0u32 } }
        {
            let reply:Option<Word> = e.invoke_contract(&to,&name,args);
            match reply {
                Some(value) => value.len() as u32,
                None => 0,
            }
        }
        pub fn attempt(e:Env, to:Address, name:Symbol, args:Vec<Val>)->bool
            calls { e.try_invoke_contract::<Option<Word>, Error>(&to,&name,args) }
            ensures { result == response(0).is_err() }
        {
            e.try_invoke_contract::<Option<Word>, Error>(&to,&name,args).is_err()
        }
    }"#;

#[test]
fn generated_and_dynamic_calls_keep_the_inner_optional_width_and_outer_invocation_status() {
    model(OPTIONAL_CLIENT);
    for changed in [
        OPTIONAL_CLIENT.replace("read(&key).is_some()", "read(&key).is_none()"),
        OPTIONAL_CLIENT.replace("try_fetch(&key).is_ok()", "try_fetch(&key).is_err()"),
        OPTIONAL_CLIENT.replace("4u32", "3u32"),
        OPTIONAL_CLIENT.replace("args).is_err()", "args).is_ok()"),
    ] {
        let bad = rejected(&changed);
        assert!(bad.contains("ensures"), "{bad}");
    }
}

#[test]
fn an_optional_byte_reply_keeps_its_width_and_does_not_change_the_public_abi() {
    for changed in [
        OPTIONAL_CLIENT.replace("type Word = [u8;4];", "type Word = [i8;4];"),
        OPTIONAL_CLIENT.replace("Option<Word>, Error", "Option<Word>, Option<Word>"),
        OPTIONAL_CLIENT.replace("Option<Word>, Error", "Option<[u16;2]>, Error"),
        OPTIONAL_CLIENT.replace(
            "Result<Option<Word>,InvokeError>",
            "Result<Option<Word>,Word>",
        ),
        OPTIONAL_CLIENT.replace(
            "key:u32)->Option<Word>",
            "key:Option<[u16;2]>)->Option<Word>",
        ),
        OPTIONAL_CLIENT.replace("Store::new(&e,&to).read(&key)", "Store::read(to,key)"),
    ] {
        let bad = error(&changed);
        assert!(
            bad.contains("fixed arrays are local") || bad.contains("generated client"),
            "{bad}"
        );
    }
    let bad = error("#[contractimpl] impl Test { pub fn header()->Option<[u8;4]> { None } }");
    assert!(bad.contains("fixed arrays are local"), "{bad}");
}

#[test]
fn a_generated_argument_needs_an_encoder_and_preserves_its_value() {
    let source = r#"
        struct Code(u32);
        impl IntoVal<Env,Val> for Code {
            fn into_val(&self,e:&Env)->Val{self.0.into_val(e)}
        }
        #[contractclient(name="Desk")]
        trait TableApi { fn lookup(x:Code)->bool; }
        #[contractclient(name="Wire")]
        trait Expected { fn lookup(x:Val)->bool; }
        #[contractimpl] impl Test {
            pub fn present(e:Env,to:Address,n:u32)->bool
                calls { Wire::new(&e,&to).lookup(&n.to_val()) }
                ensures { result == response(0) }
            {
                let client=Desk::new(&e,&to);
                client.lookup(&Code(n))
            }
        }
    "#;
    model(source);
    // The specification independently states the expected word. A
    // handwritten IntoVal is executable user code, not a declared view.
    let invokes_encoder = source.replace(
        "Wire::new(&e,&to).lookup(&n.to_val())",
        "Desk::new(&e,&to).lookup(&Code(n))",
    );
    let invalid = crate::compile(&contract(&invokes_encoder), true)
        .err()
        .expect("call rule executed an encoder");
    assert!(
        invalid.contains("pure specification expression"),
        "{invalid}"
    );
    let changed = source.replace("client.lookup(&Code(n))", "client.lookup(&Code(0))");
    let wrong = rejected(&changed);
    assert!(wrong.contains("call"), "{wrong}");
    let bad = error(&source.replace("client.lookup(&Code(n))", "Desk::lookup(to,Code(n))"));
    assert!(bad.contains("generated client"), "{bad}");

    for implementation in [
        "",
        r#"
        impl TryIntoVal<Env,Val> for Code {
            type Error=ConversionError;
            fn try_into_val(&self,e:&Env)->Result<Val,Self::Error>{Ok(self.0.into_val(e))}
        }"#,
    ] {
        let bad = error(&format!(
            r#"
            struct Code(u32); {implementation}
            #[contractclient(name="Desk")]
            trait TableApi {{fn lookup(x:Code)->bool;}}
            #[contractimpl] impl Test {{pub fn probe(){{}}}}"#
        ));
        assert!(bad.contains("local"), "{bad}");
    }
}

#[test]
fn direct_env_byte_pages_preserve_the_host_status_and_the_selected_byte_width() {
    let body = r#"
        type Word = [u8; 4];
        type Page = Vec<Word>;
        #[contractimpl] impl Test {
            pub fn load(e:Env, to:Address, name:Symbol, args:Vec<Val>)->u32
                calls { e.invoke_contract::<Option<(u32, Word)>>(&to,&name,args) }
                ensures { result == if response(0).is_some() { 4u32 } else { 0u32 } }
            {
                let reply:Option<(u32, Word)> = e.invoke_contract(&to,&name,args);
                match reply {
                    Some(pair) => pair.1.len() as u32,
                    None => 0,
                }
            }
            pub fn scan(e:Env, to:Address, name:Symbol, args:Vec<Val>)->bool
                calls { e.try_invoke_contract::<Page,InvokeError>(&to,&name,args) }
                ensures { result == response(0).is_ok() }
            {
                let reply:Result<Result<Page,ConversionError>,Result<InvokeError,InvokeError>>
                    = e.try_invoke_contract(&to,&name,args);
                reply.is_ok()
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("4u32", "3u32"),
        body.replace("reply.is_ok()", "reply.is_err()"),
    ] {
        let why = rejected(&wrong);
        assert!(why.contains("ensures"), "{why}");
    }
    let bytes = |body: &str| compile_unverified(&contract(body)).unwrap().wasm;
    let inferred = bytes(body);
    for spelling in [
        "::<Page,InvokeError>",
        "::<_,InvokeError>",
        "::<Page,_>",
        "::<_,_>",
    ] {
        let other = body
            .replace("= e.invoke_contract(", "= e.invoke_contract::<_>(")
            .replace(
                "= e.try_invoke_contract(",
                &format!("= e.try_invoke_contract{spelling}("),
            );
        assert_eq!(inferred, bytes(&other), "{spelling}");
    }
    for wrong in [
        body.replace("Page,ConversionError", "Page,Error"),
        body.replace("Page,ConversionError", "Page,u32"),
        body.replace("Result<InvokeError,InvokeError>", "Result<u32,InvokeError>"),
        body.replace("Result<InvokeError,InvokeError>", "Result<Error,Error>"),
        body.replace("type Word = [u8; 4]", "type Word = [u16; 4]"),
        body.replace(
            "= e.try_invoke_contract(",
            "= e.try_invoke_contract::<Page, [u8;4]>(",
        ),
    ] {
        assert!(!error(&wrong).is_empty(), "{wrong}");
    }
    let missing = error("#[contractimpl] impl Test { pub fn missing(e:Env, x:Address, n:Symbol, v:Vec<Val>) { let _ = e.try_invoke_contract::<_,Error>(&x,&n,v); }}");
    assert!(missing.contains("provide result types"), "{missing}");
}

#[test]
fn inferred_try_invocations_keep_the_successful_payload_separate_from_host_errors() {
    let body = r#"
        type Reply = Result<Option<Val>, Error>;
        #[contractimpl] impl Test {
            pub fn fetch(e:Env, to:Address, name:Symbol, args:Vec<Val>)->bool {
                let reply:Result<Result<Reply,Error>,Result<Error,InvokeError>>
                    = e.try_invoke_contract(&to,&name,args);
                match reply { Ok(Ok(Ok(payload))) => payload.is_none(), _ => false }
            }
        }"#;
    let bytes = |body: &str| compile_unverified(&contract(body)).unwrap().wasm;
    let explicit = body.replace(
        "try_invoke_contract(",
        "try_invoke_contract::<Reply,Error>(",
    );
    assert_eq!(bytes(body), bytes(&explicit));
    let wrong = error(&body.replace("Reply,Error>", "Reply,ConversionError>"));
    assert!(wrong.contains("expected"), "{wrong}");
}

#[test]
fn nested_byte_codecs_are_for_local_replies_and_never_expand_the_public_spec() {
    let source = include_str!("../host/tests/fallible/page_gateway.rs");
    let bytes = compile_unverified(source).unwrap().wasm;
    let spec = interface(&bytes, "PageApi").unwrap().source;
    for name in ["first", "count", "checked", "label", "sparse"] {
        assert!(spec.contains(&format!("fn {name}(")), "{spec}");
    }
    assert!(!spec.contains("[u8;"), "{spec}");
    for ty in [
        "Option<(u32,[u8;4])>",
        "Vec<Option<Result<[u8;4],Error>>>",
        "Map<u32,Result<Option<[u8;4]>,Error>>",
        "Map<u32,Option<Vec<[u8;4]>>>",
    ] {
        let why = error(&format!(
            "#[contractimpl] impl Test {{pub fn bad(v:{ty})->{ty}{{v}}}}"
        ));
        assert!(why.contains("fixed arrays are local"), "{ty}: {why}");
    }
}

#[test]
fn nested_byte_arguments_and_replies_stay_local_to_the_caller() {
    let source = concat!(
        "#![no_std]\n",
        include_str!("../host/tests/fallible/byte_gateway.rs")
    );
    let bytes = compile_unverified(source).unwrap().wasm;
    let header = interface(&bytes, "Gateway").unwrap().source;
    assert!(
        header.contains("fn grouped(") && !header.contains("[u8;") && !header.contains("fn group("),
        "{header}"
    );
    for (from, to) in [
        ("Option<[u8; 4]>", "Option<[i8; 4]>"),
        ("Result<[u8; 4], Error>", "Result<[i8; 4], Error>"),
        ("(u32, [u8; 4])", "(u32, [u16; 4])"),
        ("Map<u32, Vec<[u8; 4]>>", "Map<u32, Vec<[u16; 4]>>"),
    ] {
        assert!(source.contains(from), "{from}");
        let why = compile_unverified(&source.replacen(from, to, 1))
            .err()
            .unwrap();
        assert!(why.contains("fixed arrays are local"), "{why}");
    }
}

#[test]
fn lint_and_doc_attributes_preserve_a_standalone_alias_clients_result_channels() {
    let wasm = |body: &str| compile_unverified(&contract(body)).unwrap().wasm;
    for source in [
        TYPED.to_owned(),
        TYPED.replace("-> Reply;", "-> Result<u32,Legacy>;"),
    ] {
        let decorated = source
            .replace("#[contractclient", "#[allow(dead_code)] #[contractclient")
            .replace(
                "pub trait Read",
                "/// Remote service\n#[allow(clippy::unused_self)] pub trait Read",
            );
        assert_eq!(wasm(&source), wasm(&decorated));
    }
}
