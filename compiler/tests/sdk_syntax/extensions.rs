use crate::{contract, error, model};
use rattle_soroban::compile_unverified;

#[test]
fn private_byte_arrays_retain_the_element_type_of_sdk_reads_pops_and_iterators() {
    compile_unverified(include_str!("../host/tests/values/wire/storage_order.rs")).unwrap();
}

#[test]
fn paired_error_adapters_preserve_the_encoded_sdk_error_and_invocation_classification() {
    let source = include_str!("../parity/extensions/contract.rt");
    for name in ["contract_error", "invocation_error"] {
        let proof = rattle_soroban::compile_function(source, name).unwrap();
        let checks = proof.checks.unwrap();
        rattle_soroban::verifier::verify(&proof.wasm, &checks.contracts, None).unwrap();
    }
}

#[test]
fn client_errors_use_declared_discriminants_before_becoming_sdk_errors_again() {
    let body = r#"
        #[contracterror] #[repr(u32)] pub enum Status { Suspended = 7, High = 4294967295 }
        #[contractimpl] impl Test {
            pub fn recover(e:Env, a:Address, n:Symbol, v:Vec<Val>) -> u32
                calls { e.try_invoke_contract::<u32,Status>(&a,&n,v) }
                ensures { result == 0 || result == 7 || result == u32::MAX }
                ensures { result == 0 || Error::from_contract_error(result) == response(0).unwrap_err() }
                ensures { response(0).is_ok() || !response(0).unwrap_err().is_type(ScErrorType::Contract)
                    || response(0).unwrap_err().get_code() != 7 || result == 7 }
            {
                match e.try_invoke_contract::<u32,Status>(&a,&n,v) {
                    Err(Ok(status)) => Error::from(status).get_code(),
                    _ => 0
                }
            }
        }
    "#;
    model(body);
    for code in ["7", "u32::MAX"] {
        let wrong = body.replace(
            "result == 0 || result == 7 || result == u32::MAX",
            &format!("result != {code}"),
        );
        assert!(!crate::rejected(&wrong).is_empty());
    }
}

#[test]
fn generated_contract_error_methods_keep_success_separate_from_failure() {
    model(
        r#"
        #[contracterror] #[repr(u32)] pub enum Status { Missing = 3, High = 4294967295 }
        #[contractimpl] impl Test {
            pub fn valid(n:u32) -> bool
                reads {}
                ensures { result == (n == 3 || n == u32::MAX) }
            {
                let mut once=0;
                let decoded = Status::try_from({ once+=1; Error::from_contract_error(n) });
                assert!(once == 1);
                decoded.is_ok()
            }
            pub fn round_trip(n:u32)->u32
                reads {}
                ensures { result == n }
            {
                let err=Error::from_contract_error(n);
                let decoded:Result<Status,Error>=(&err).try_into();
                match decoded {
                    Ok(status) => Error::from(&status).get_code(),
                    Err(other) => other.get_code()
                }
            }
            pub fn invoke(n:u32) -> bool
                reads {}
                ensures { result == (n == 3 || n == u32::MAX) }
            {
                let e:InvokeError=Error::from_contract_error(n).into();
                let pending:Result<Status,InvokeError>=TryFrom::try_from(&e);
                match pending {
                    Ok(s) => {
                        let external:InvokeError=Into::into(s);
                        matches!(external,InvokeError::Contract(code) if code == n)
                    }
                    Err(InvokeError::Contract(code)) => code != n,
                    Err(InvokeError::Abort) => true
                }
            }
            pub fn matching_number() -> bool reads {} ensures { result } {
                let raw = Error::from_type_and_code(ScErrorType::Storage, ScErrorCode::MissingValue);
                let invoke = InvokeError::from(raw);
                let host:Result<Status,Error>=TryInto::<Status>::try_into(raw);
                host.is_err() && matches!(Status::try_from(invoke),Err(InvokeError::Abort))
                    && matches!(Status::try_from(&InvokeError::Abort),Err(InvokeError::Abort))
            }
            pub fn traits(n:u32) -> u32 reads {} ensures { result == n } {
                let invocation=InvokeError::Contract(n);
                let decoded = <Status as TryFrom<&InvokeError>>::try_from(&invocation);
                match decoded {
                    Ok(known) => <Error as From<Status>>::from(known).get_code(),
                    Err(InvokeError::Contract(code)) => code,
                    Err(InvokeError::Abort) => 0
                }
            }
        }
    "#,
    );
}

#[test]
fn generated_error_targets_flow_back_through_unwrap_and_ok() {
    model(
        r#"
        #[contracterror] #[repr(u32)] pub enum Fault { Busy = 3, Full = 7 }
        #[contractimpl] impl Test {
            pub fn decode(n:u32) -> bool
                reads {}
                ensures { result == (n == 3 || n == 7) }
            {
                let raw = Error::from_contract_error(n);
                let status:Option<Fault> = (&raw).try_into().ok();
                status.is_some()
            }
            pub fn require(n:u32) -> u32
                reads {}
                requires { n == 3 || n == 7 }
                traps_if { n != 3 && n != 7 }
                ensures { result == n }
            {
                let status:Fault = TryFrom::try_from(InvokeError::Contract(n)).unwrap();
                Error::from(status).get_code()
            }
        }
        "#,
    );
}

#[test]
fn sdk_conversions_respect_inherent_methods_and_local_functions() {
    model(
        r#"
        #[contracterror] #[repr(u32)] pub enum Fault { Busy = 3 }
        impl Fault { fn from(_n:u32)->Self { Self::Busy } }
        fn from(raw:Fault)->u32 { Error::from(raw).get_code() }
        #[contractimpl] impl Test {
            pub fn code(n:u32) -> u32 reads {} ensures { result == 3 } {
                from(Fault::from(n))
            }
        }
        "#,
    );
}

#[test]
fn sdk_conversions_require_the_declared_target_and_trait_arguments() {
    for (stmt, expected) in [
        ("let _=Fault::try_from::<Error>(raw);", "expected a name"),
        (
            "let _=<Fault as TryFrom<3>>::try_from(raw);",
            "expected a name",
        ),
        (
            "let _=<Fault as TryFrom<Error,Error>>::try_from(raw);",
            "expected a name",
        ),
        (
            "let _:Result<[u8;4],ConversionError>=BytesN::try_from(b);",
            "try_from",
        ),
        ("let _:Option<Normal>=raw.try_into().ok();", "try_into"),
        ("let _:Fault=Fault::try_from(raw).ok();", "expected"),
        ("let _:Fault=Normal::try_from(raw).unwrap();", "try_from"),
        (
            "let _=<&Fault as TryFrom<Error>>::try_from(raw);",
            "expected a name",
        ),
        ("let _=TryInto::<&Fault>::try_into(raw);", "expected a name"),
    ] {
        let text = error(&format!(
            "#[contracterror] #[repr(u32)] pub enum Fault {{ Busy=3 }}
             #[contracttype] pub enum Normal {{ First=3 }}
             #[contractimpl] impl Test {{
                pub fn invalid(raw:Error,b:Bytes){{ {stmt} }}
             }}"
        ));
        assert!(text.contains(expected), "{stmt}: {text}");
    }
}

#[test]
fn generated_contract_error_checks_reject_the_wrong_category_and_unknown_code() {
    for init in [
        "Error::from_type_and_code(ScErrorType::Auth,ScErrorCode::MissingValue)",
        "Error::from_contract_error(4u32)",
        "InvokeError::Contract(0u32)",
        "InvokeError::Abort",
    ] {
        let why = crate::rejected(&format!(
            "#[contracterror] #[repr(u32)] pub enum Status {{ Missing = 3 }}
            #[contractimpl] impl Test {{
                pub fn mismatch() -> bool reads {{}} ensures {{ result }} {{
                    Status::try_from({init}).is_ok()
                }}
            }}"
        ));
        assert!(!why.is_empty(), "{init}");
    }
}

#[test]
fn ordinary_enums_and_values_are_not_generated_sdk_errors() {
    for (expr, expected) in [
        ("Error::from(Normal::First)", "no generated"),
        ("Fault::try_from(1u32)", "no generated"),
        ("Fault::try_from(raw)", "no generated"),
        ("InvokeError::from((&e))", "no generated"),
        ("Error::from(InvokeError::Abort)", "no generated"),
        ("InvokeError::Contract(1,2)", "argument"),
        ("<Fault as TryFrom<InvokeError>>::try_from(e)", "expected"),
    ] {
        let text = error(&format!(
            "#[contracterror] #[repr(u32)] pub enum Fault {{ First=3 }}
             #[contracttype] pub enum Normal {{ First=3 }}
             #[contractimpl] impl Test {{
                pub fn mismatch(e:Error,raw:Val){{ let _={expr}; }}
             }}"
        ));
        assert!(text.contains(expected), "{expr}: {text}");
    }
}

#[test]
fn sdk_error_conversions_leave_local_error_names_intact() {
    model(
        r#"
        #[contracterror] #[repr(u32)] pub enum Error { Busy = 2 }
        #[contracterror] #[repr(u32)] pub enum InvokeError { Down = 7 }
        #[contractimpl] impl Test {
            pub fn local() -> bool reads {} ensures { result } {
                let raw:soroban_sdk::Error=Error::Busy.into();
                let accepted:Result<Error,_>=TryFrom::<_>::try_from(raw);
                let other=soroban_sdk::Error::from(InvokeError::Down);
                accepted.is_ok() && matches!(InvokeError::try_from(other), Ok(InvokeError::Down))
            }
        }
        "#,
    );
}

#[test]
fn wide_word_conversion_and_optional_collection_errors_are_sdk_errors() {
    compile_unverified(&contract(
        r#"
        use soroban_sdk::xdr::FromXdr;
        #[contractimpl] impl Test {
            pub fn from_bytes(e:Env, bytes:Bytes)->u32 {
                let n:Result<i64,Error> = i64::from_xdr(&e, &bytes);
                match n { Ok(_) => 0, Err(reason) => reason.get_code() }
            }
            pub fn round_trip(e:Env, raw:Val)->u32 {
                let parsed:Result<Option<u128>,Error> = raw.try_into_val(&e);
                match parsed {
                    Err(reason) => reason.get_code(),
                    Ok(n) => {
                        let value:Result<Val,Error> = n.try_into_val(&e);
                        match value { Ok(_) => 0, Err(reason) => reason.get_code() }
                    }
                }
            }
            pub fn lookup(values:Map<u32,Option<i64>>, key:u32)->u32 {
                let attempt:Result<Option<Option<i64>>,_> = values.try_get(key);
                match attempt {
                    Ok(None) => 0,
                    Ok(Some(None)) => 1,
                    Ok(Some(Some(_))) => 2,
                    Err(reason) => reason.get_code(),
                }
            }
            pub fn scan(items:Vec<u64>)->u32 {
                for value in items.try_iter() {
                    if let Err(reason) = value { return reason.get_code(); }
                }
                0
            }
            pub fn payload(e:Env, account:Address, method:Symbol, args:Vec<Val>)->u32 {
                match e.try_invoke_contract::<i128,Error>(&account,&method,args) {
                    Ok(Err(error)) => error.get_code(),
                    _ => 0,
                }
            }
        }"#,
    ))
    .unwrap();
}

#[test]
fn wide_word_rejections_have_the_value_unexpected_type_code() {
    let check = r#"
        use soroban_sdk::xdr::{ScErrorType, ScErrorCode};
        #[contractimpl] impl Test {
            pub fn assess(e:Env, raw:Val)->bool
                reads {} ensures { result }
            {
                let parsed:Result<i128, Error> = raw.try_into_val(&e);
                match parsed {
                    Ok(_) => true,
                    Err(reason) => reason.is_type(ScErrorType::Value)
                        && reason.is_code(ScErrorCode::UnexpectedType),
                }
            }
        }"#;
    model(check);
    let changed = check.replace("UnexpectedType", "UnexpectedSize");
    let failure = crate::rejected(&changed);
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn wide_word_errors_do_not_change_the_conversion_errors_of_sdk_handles() {
    for (target, wrong_error) in [
        ("i64", "ConversionError"),
        ("u64", "ConversionError"),
        ("i128", "ConversionError"),
        ("u128", "ConversionError"),
        ("Option<u128>", "ConversionError"),
        ("u32", "Error"),
        ("Option<i32>", "Error"),
        ("U256", "Error"),
        ("I256", "Error"),
        ("Timepoint", "Error"),
        ("Duration", "Error"),
        ("BytesN<8>", "Error"),
    ] {
        let failure = error(&format!(
            r#"#[contractimpl] impl Test {{
                pub fn read(e:Env,raw:Val) {{
                    let _:Result<{target},{wrong_error}> = raw.try_into_val(&e);
                }}
            }}"#
        ));
        assert!(failure.contains("expected"), "{target}: {failure}");
    }
    let failure = error(
        r#"#[contractimpl] impl Test {
            pub fn peek(values:Vec<i128>) {
                let _:Result<Option<i128>,ConversionError> = values.try_first();
            }
        }"#,
    );
    assert!(failure.contains("expected"), "{failure}");
}

#[test]
fn result_conversions_retain_the_sdk_error_in_both_directions() {
    let body = contract(
        r#"
        #[contracterror] #[repr(u32)] pub enum PriceError { TooLarge = 3 }
        type Quote = Result<u32, PriceError>;
        #[contractimpl] impl Test {
            pub fn inspect(e:Env, raw:Val)->u32 {
                let decoded:Result<Quote,_> = Quote::try_from_val(&e,&raw);
                match decoded {
                    Ok(quote) => {
                        let encoded:Result<Val,Error> = quote.try_into_val(&e);
                        match encoded { Ok(_) => 0, Err(reason) => reason.get_code() }
                    }
                    Err(reason) => reason.get_code(),
                }
            }
            pub fn arbitrary(e:Env, raw:Val)->bool {
                let parsed:Result<Result<Val,PriceError>,Error> = raw.try_into_val(&e);
                match parsed {
                    Ok(Ok(v)) => v.is_void(),
                    Ok(Err(PriceError::TooLarge)) => false,
                    Err(reason) => reason.get_code() != 0,
                }
            }
        }"#,
    );
    compile_unverified(&body).unwrap();
}

#[test]
fn result_optional_dynamic_payloads_decode_void_before_the_result_and_reencode_it() {
    let body = contract(
        r#"
        #[contracterror] #[repr(u32)] pub enum PriceError { TooLarge = 3 }
        type Reply = Option<Result<Val,PriceError>>;
        #[contractimpl] impl Test {
            pub fn check(e:Env, raw:Val)->u32 {
                let decoded:Result<Reply,Error> = raw.try_into_val(&e);
                match decoded {
                    Ok(value) => {
                        let encoded:Result<Val,Error> = value.try_into_val(&e);
                        match encoded {
                            Ok(v) => if v.is_void() { 1 } else { 0 },
                            Err(reason) => reason.get_code(),
                        }
                    }
                    Err(reason) => reason.get_code(),
                }
            }
            pub fn forwarded(e:Env, raw:Val)->Val {
                let decoded = Reply::try_from_val(&e, &raw);
                decoded.unwrap().into_val(&e)
            }
        }"#,
    );
    compile_unverified(&body).unwrap();
}

#[test]
fn result_outer_status_is_independent_of_an_inner_error_tag() {
    let rule = r#"
        #[contracterror] #[repr(u32)] pub enum PriceError { TooLarge = 3 }
        #[contractimpl] impl Test {
            pub fn flag(rejected:bool)->bool
                reads {} ensures { result == rejected }
            {
                let quote: Result<Option<Result<u32,PriceError>>,Error> =
                    if rejected { Err(Error::from_contract_error(3)) }
                    else { Ok(Some(Err(PriceError::TooLarge))) };
                quote.is_err()
            }
        }"#;
    model(rule);
    let changed = rule.replace("quote.is_err()", "quote.is_ok()");
    let failure = crate::rejected(&changed);
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn result_vec_conversions_report_the_exact_failure_on_lookup_and_iteration() {
    compile_unverified(&contract(
        r#"
        #[contracterror] #[repr(u32)] pub enum PriceError { TooLarge = 3 }
        type Quote = Result<u32, PriceError>;
        #[contractimpl] impl Test {
            pub fn lookup(items:Vec<Quote>, n:u32)->u32 {
                let first:Result<Option<Quote>,Error> = items.try_get(n);
                match first {
                    Ok(Some(Err(PriceError::TooLarge))) => 1,
                    Err(reason) => reason.get_code(),
                    _ => 0,
                }
            }
            pub fn scan(items:Vec<Quote>)->u32 {
                for item in items.try_iter() {
                    if let Err(reason) = item { return reason.get_code(); }
                }
                0
            }
        }"#,
    ))
    .unwrap();
}

#[test]
fn result_alias_client_exposes_the_inner_conversion_error_as_sdk_error() {
    compile_unverified(&contract(
        r#"
        #[contracterror] #[repr(u32)] pub enum PriceError { TooLarge = 3 }
        type Quote = Result<u32, PriceError>;
        #[contractclient(name="Remote")] trait Api { fn quote(e:Env)->Quote; }
        #[contractimpl] impl Test {
            pub fn check(e:Env, target:Address)->u32 {
                match Remote::new(&e,&target).try_quote() {
                    Ok(Err(reason)) => reason.get_code(),
                    Err(Ok(reason)) => reason.get_code(),
                    _ => 0,
                }
            }
        }"#,
    ))
    .unwrap();
}

#[test]
fn result_conversions_do_not_retype_unrelated_errors() {
    for (body, reason) in [
        ("if let Err(reason) = plain.try_get(0) { let _ = reason.get_code(); }", "get_code on ConversionError"),
        ("for item in prices.try_iter() { if let Err(reason) = item { let _ = reason.get_code(); } }", "get_code on ConversionError"),
        ("let _:Result<Quote,ConversionError> = raw.try_into_val(&e);", "expected"),
    ] {
        let failure = error(&format!(
            r#"
            #[contracterror] #[repr(u32)] pub enum PriceError {{ TooLarge = 3 }}
            type Quote = Result<u32, PriceError>;
            #[contractimpl] impl Test {{
                pub fn check(e:Env,raw:Val,plain:Vec<u32>,prices:Map<u32,Quote>) {{ {body} }}
            }}"#
        ));
        assert!(failure.contains(reason), "{body}: {failure}");
    }
}

#[test]
fn reserved_account_implementations_need_the_sdk_attribute() {
    let err = error("impl CustomAccountInterface for Test {}");
    assert!(err.contains("use #[contractimpl]"), "{err}");
}

#[test]
fn the_sdk_authorization_namespace_recognizes_constructor_contexts() {
    compile_unverified(&contract("use soroban_sdk::auth::{ContractExecutable,ContractExecutableRef,CreateContractHostFnContext,CreateContractWithConstructorHostFnContext};
    #[contractimpl] impl Test { pub fn f(c:CreateContractWithConstructorHostFnContext){let _=c;} }")).unwrap();
}

#[test]
fn authorization_globs_follow_public_reexports_and_inject_only_reached_types() {
    let example = r#"
        use soroban_sdk::auth::*;
        #[contractimpl] impl Test {
            pub fn entry(c:ContractContext)->Symbol { c.fn_name }
            pub fn deployment(code:ContractExecutable) -> ContractExecutable { code }
        }
    "#;
    let build = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    let direct = build(&example.replace("auth::*", "auth::{ContractContext, ContractExecutable}"));
    for path in [
        "use soroban_sdk::auth::*;",
        "use auth::*;",
        "use soroban_sdk::auth as a; use a::*;",
        "mod api {pub use soroban_sdk::auth::*;} use api::*;",
    ] {
        assert_eq!(
            build(&example.replace("use soroban_sdk::auth::*;", path)),
            direct
        );
    }
    let conflicting = example.replace(
        "use soroban_sdk::auth::*;",
        "mod local { #[contracttype] pub struct ContractContext {pub x:u32} } use local::*; use auth::*;",
    );
    assert!(error(&conflicting).contains("ambiguous glob import"));
}

#[test]
fn a_crypto_glob_preserves_the_custom_account_payload_check() {
    let source = r#"
        use auth::*;
        use crypto::*;
        #[contractimpl] impl CustomAccountInterface for Test {
            type Signature = ();
            type Error = Error;
            fn __check_auth(e:Env, digest:Hash<32>, s:Self::Signature, c:Vec<Context>)->Result<(),Self::Error> { Ok(()) }
        }
    "#;
    compile_unverified(&contract(source)).unwrap();
    assert!(error(&source.replace("Hash<32>", "BytesN<32>")).contains("argument types"));
    for path in [
        "auth::Missing",
        "crypto::utils",
        "testutils",
        "testutils::mock_auth",
        "internal",
        "auth::ContractContext",
    ] {
        let err = error(&format!(
            "use soroban_sdk::{path}::*; #[contractimpl] impl Test {{ pub fn f() {{}} }}"
        ));
        assert!(err.contains("supported SDK") && err.contains(path), "{err}");
    }
}

#[test]
fn an_associated_signature_type_cannot_be_generic() {
    let err =
        error("#[contractimpl] impl CustomAccountInterface for Test {type Signature<T> = T;}");
    assert!(err.contains("concrete Signature"), "{err}");
}

#[test]
fn duplicate_associated_types_are_rejected() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Signature=();}");
    assert!(err.contains("once each"), "{err}");
}

#[test]
fn an_account_requires_both_associated_types() {
    let err = error("#[contractimpl] impl CustomAccountInterface for Test {type Error=Error;}");
    assert!(err.contains("requires Signature and Error"), "{err}");
}

#[test]
fn an_ordinary_method_cannot_implement_the_reserved_trait() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Error;fn run(){}}");
    assert!(err.contains("single fn __check_auth"), "{err}");
}

#[test]
fn authentication_cannot_omit_the_context_vector() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Error;fn __check_auth(e:Env,h:Hash<32>,s:Self::Signature){}}");
    assert!(err.contains("expects Env, Hash<32>"), "{err}");
}

#[test]
fn a_bytes_argument_cannot_stand_in_for_the_trusted_hash() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Error;fn __check_auth(e:Env,h:BytesN<32>,s:Self::Signature,c:Vec<Context>){}}");
    assert!(err.contains("argument types"), "{err}");
}

#[test]
fn authentication_requires_an_explicit_result() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Error;fn __check_auth(e:Env,h:Hash<32>,s:Self::Signature,c:Vec<Context>){}}");
    assert!(err.contains("must return Result"), "{err}");
}

#[test]
fn authentication_cannot_substitute_its_error_type() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Denied;fn __check_auth(e:Env,h:Hash<32>,s:Self::Signature,c:Vec<Context>)->Result<(),Other>{}}");
    assert!(err.contains("declared Error"), "{err}");
}

#[test]
fn only_the_real_account_payload_preserves_hash_provenance() {
    compile_unverified(&contract("use soroban_sdk::{auth::{CustomAccountInterface,Context},crypto::Hash};
        #[contractimpl] impl CustomAccountInterface for Test {
            type Signature=BytesN<64>;
            type Error=Error;
            fn __check_auth(e:Env,h:Hash<32>,s:Self::Signature,c:Vec<Context>)->Result<(),Self::Error>{
                let _:BytesN<32>=h.to_bytes();
                let _=e.crypto().secp256k1_recover(&h,&s,0);
                Ok(())
            }
        }")).unwrap();
}

#[test]
fn a_function_like_associated_constant_needs_a_numeric_receiver() {
    let err = error("#[contractimpl] impl Test {pub fn f()->u32 {Bytes::BITS}}");
    assert!(err.contains("Bytes::BITS"), "{err}");
}

#[test]
fn nonliteral_doc_attributes_are_not_used_as_executable_input() {
    model(
        r#"#[contractimpl] impl Test {#[doc(hidden)] #[doc=concat!("skip")] pub fn f()->u32 reads { } {1}}"#,
    );
}

#[test]
fn sdk_conversion_traits_need_a_target_and_the_right_environment() {
    for (stmt, expected) in [
        ("let _:Result = raw;", "Result"),
        ("let _:Result<u32> = raw;", "Result"),
        (
            "let _:Result<u32,ConversionError> = raw.into_val(&e);",
            "local SDK result",
        ),
        (
            "let _=raw.try_into_val(&e);",
            "give the conversion a target",
        ),
        (
            "let _:u32=raw.try_into_val(&e);",
            "give the conversion a target",
        ),
        ("let _=u32::try_from_val::<Val>(&e,&raw);", "name"),
        (
            "let _:u32=raw.try_into_val::<u32>(&e).unwrap();",
            "type arguments",
        ),
        ("let _:u64=Gen::gen(&e);", "PRNG"),
        ("let mut n=0u64; Fill::fill(&mut n,&e);", "PRNG"),
        ("let _=GenRange::gen_range();", "PRNG"),
        ("let _=u32::try_from_val(&e,&true);", "cannot convert"),
        ("let _:u8=FromVal::from_val(&e,&raw);", "local Rust values"),
    ] {
        let body = format!("#[contractimpl] impl Test {{pub fn f(e:Env,raw:Val){{{stmt}}}}}");
        let err = error(&body);
        assert!(err.contains(expected), "{body} - {err}");
    }
    model(
        r#"
       #[contractimpl] impl Test {
           pub fn check(e:Env,x:u32)->bool reads {} {
               assert_in_contract!(&e);
               let pair:Result<Vec<Val>, ConversionError> = (x,true).try_into_val(&e);
               pair.is_ok()
           }
       }"#,
    );
}

#[test]
fn argument_and_event_attributes_fail_before_they_can_change_a_signature() {
    for (declaration, expected) in [
        (
            "#[contractargs] trait T { fn f(); }",
            "give #[contractargs] a name",
        ),
        ("#[contractargs(name=1)]trait T {}", "string"),
        (
            "#[contractclient]trait T<X>{fn a(x:X);}",
            "concrete signatures",
        ),
        ("#[contractclient]trait T:Other{fn a();}", "inheritance"),
        ("#[missing]trait T{fn a();}", "expected #[contractclient]"),
        (
            "#[contractclient] trait T{fn __constructor();}",
            "reserved contract entry",
        ),
        (
            "#[contractargs(name=\"A\")]trait T{fn __hidden();}",
            "reserved contract entry",
        ),
        (
            "#[contracttype]struct TestArgs{n:u32}",
            "duplicate generated",
        ),
        (
            "#[contractevent(sparse,data_format=\"vec\")]pub struct E{pub n:u32}",
            "sparse requires",
        ),
        (
            "#[contractimpl] impl token::TokenInterface for Test{}",
            "missing required",
        ),
    ] {
        let err = error(&format!(
            "{declaration} #[contractimpl] impl Test {{pub fn run(){{}}}}"
        ));
        assert!(err.contains(expected), "{declaration} - {err}");
    }
    model(
        r#"#[contractevent(sparse)]pub struct E{pub n:Option<u32>}
          #[contractimpl] impl Test {pub fn f() -> bool ensures {result} {true}}"#,
    );
}

#[test]
fn one_specialization_can_be_a_callback_with_an_expected_result() {
    model(
        r#"fn copy<T:Copy>(n:T)->T{n}
        #[contractimpl] impl Test {
            pub fn run(n:Option<u32>)->Option<u32> ensures {result==n} { n.map(copy) }
        }"#,
    );
}

#[test]
fn function_proof_follows_external_dependencies_in_local_blocks() {
    let body = contract(
        r#"#[contractimpl] impl Test{
        pub fn run(n:Option<u32>)->u32 reads {} {
            n.map(|x|{if x==0{return 42u32;}Self::next(x)}).unwrap_or(0)
        }
        pub fn next(n:u32)->u32 ensures {result>=n} {n.saturating_add(1)}
    }"#,
    );
    let proof = rattle_soroban::compile_function(&body, "run")
        .unwrap()
        .checks
        .unwrap();
    assert!(proof.rattle_source.contains("next"));
}

#[test]
fn sdk_conversions_cross_the_byte_array_boundary_without_exporting_an_array() {
    model(
        r#"#[contractimpl] impl Test {
        pub fn transfer(e:Env, n:u32)->BytesN<4> reads{} ensures{result.len()==4} {
            let data = n.to_be_bytes();
            let fixed=BytesN::<4>::from_val(&e,&data);
            let copy:[u8;4]=FromVal::from_val(&e,&fixed);
            let roundtrip:Result<BytesN<4>,ConversionError>=copy.try_into_val(&e);
            roundtrip.unwrap()
        }
        pub fn view(e:Env,n:u32)->(Bytes,Bytes,Val) reads{} {
            let data=n.to_be_bytes();
            let slice=&data[1..];
            (Bytes::from_val(&e,&slice),data.into_val(&e),slice.into_val(&e))
        }
        pub fn title(e:Env)->(Bytes,String,Val) reads{} {
            let text="crème";
            (Bytes::from_val(&e,&text),String::from_val(&e,&text),text.into_val(&e))
        }
    }"#,
    );
}

#[test]
fn sdk_array_conversions_check_the_tag_and_length_before_reading() {
    model(
        r#"#[contractimpl] impl Test {
        pub fn probe(e:Env,v:Val)->Option<u32> reads{} {
            let bytes:Result<[u8;4],Error>=v.try_into_val(&e);
            bytes.ok().map(|a|u32::from_be_bytes(a))
        }
        pub fn demand(e:Env,v:Val)->u32 reads{} {
            let bytes=<[u8;4]>::from_val(&e,&v);
            u32::from_be_bytes(bytes)
        }
        pub fn inferred(e:Env,v:Val)->bool reads{} {
            let bytes:Result<[u8;4],_>=TryFromVal::try_from_val(&e,&v);
            bytes.is_ok()
        }
        pub fn copy(e:Env,v:BytesN<2>)->u32 reads{} {
            let bytes=<[u8;2]>::try_from_val(&e,&v).unwrap();
            u16::from_be_bytes(bytes) as u32
        }
    }"#,
    );
}

#[test]
fn sdk_conversions_preserve_widths_and_do_not_admit_arbitrary_arrays() {
    for (body, reason) in [
        (
            "let _=BytesN::<3>::from_val(&e,&n.to_le_bytes());",
            "same length",
        ),
        ("let _=<[u8;1]>::from_val(&e,&fixed);", "same length"),
        ("let _=Bytes::from_val(&e,&[n, n]);", "fixed arrays"),
        ("let _=<[u16;2]>::try_from_val(&e,&v);", "fixed arrays"),
        ("let _=<[u8;2]>::from_val(&e);", "argument"),
        ("let _=<[u8;2]>::from_val(&n,&v);", "Env"),
        (
            "let _:Result<[u8;2],ConversionError>=v.try_into_val(&e);",
            "expected",
        ),
    ] {
        let diagnostic = error(&format!(
            "#[contractimpl] impl Test {{pub fn f(e:Env,n:u32,v:Val,fixed:BytesN<2>){{{body}}}}}"
        ));
        assert!(diagnostic.contains(reason), "{body}: {diagnostic}");
    }
}

#[test]
fn sdk_error_kinds_and_codes_require_their_own_xdr_variants() {
    for (body, reason) in [
        ("Error::from_contract_error()", "expected Error::"),
        ("Error::from_contract_error(false)", "U32"),
        (
            "Error::from_scerror(ScError::Storage(ScErrorType::Auth))",
            "ScErrorCode",
        ),
        (
            "Error::from_type_and_code(ScErrorCode::MissingValue,ScErrorType::Value)",
            "ScErrorType",
        ),
        ("Error::from_type_and_code(ScErrorType::Value,7)", "name"),
        (
            "Error::from_type_and_code(ScErrorType::Unknown,ScErrorCode::MissingValue)",
            "ScErrorType",
        ),
        ("v.get_code(123)", "argument"),
        ("v.is_code(ScErrorType::Value)", "ScErrorCode"),
        ("v.is_type(ScErrorCode::MissingValue)", "ScErrorType"),
        ("v.is_code()", "argument"),
    ] {
        let err = error(&format!(
            "#[contractimpl]impl Test {{pub fn check(v:Error){{let _={body};}}}}"
        ));
        assert!(err.contains(reason), "{body}: {err}");
    }
}

#[test]
fn error_queries_preserve_the_full_code_and_evaluate_the_constructor_input_once() {
    model(
        r#"#[contractimpl] impl Test {
        pub fn check(n:u32)->u32 reads{} ensures{result==n} {
            let mut count=0u32;
            let e=Error::from_scerror(ScError::Contract({count+=1;n}));
            assert!(count==1 && e.is_type(ScErrorType::Contract));
            e.get_code()
        }
        pub fn classify()->bool reads{} ensures{result} {
            let e=Error::from_type_and_code(ScErrorType::Auth,ScErrorCode::InvalidAction);
            e.is_type(ScErrorType::Auth) && e.is_code(ScErrorCode::InvalidAction)
        }
    }"#,
    );
    let bad = crate::rejected(
        r#"#[contractimpl] impl Test {
        pub fn wrong(n:u32)->bool ensures{result} {
            Error::from_contract_error(n).is_type(ScErrorType::Storage)
        }
    }"#,
    );
    assert!(!bad.is_empty());
}

#[test]
fn the_remote_abort_payload_is_canonical_even_with_a_declared_error_channel() {
    for error in ["InvokeError", "Status"] {
        let (abort, contract) = if error == "InvokeError" {
            ("Err(Ok(failure))", "Err(Ok(InvokeError::Contract(_)))")
        } else {
            ("Err(Err(failure))", "Err(Err(InvokeError::Contract(_)))")
        };
        let body = format!(
            r#"
            #[contracterror] #[repr(u32)] pub enum Status {{ Suspended = 7 }}
            #[contractimpl] impl Test {{
                pub fn failed(e:Env, a:Address, n:Symbol, v:Vec<Val>) -> bool
                    calls {{ e.try_invoke_contract::<u32,{error}>(&a,&n,v) }}
                    ensures {{ result == (response(0).is_err() &&
                             !response(0).unwrap_err().is_type(ScErrorType::Contract)) }}
                {{
                    match e.try_invoke_contract::<u32,{error}>(&a,&n,v) {{
                        {contract} => false,
                        {abort} => failure == InvokeError::Abort,
                        _ => false,
                    }}
                }}
            }}
        "#
        );
        model(&body);
        for changed in [
            body.replace("failure == InvokeError::Abort", "false"),
            body.replace(
                &format!("{contract} => false"),
                &format!("{contract} => true"),
            ),
        ] {
            assert!(crate::rejected(&changed).contains("ensures"));
        }
    }
}

#[test]
fn a_rust_local_named_result_does_not_bind_the_postcondition() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn apply(x:u32) -> u32
                reads {}
                ensures { result == if x==0 {7u32} else {11u32} }
            {
                let result = x.checked_sub(1);
                let (result, marker) = match result {
                    Some(_) => (9u32,2u32),
                    None => (6u32,1u32),
                };
                result + marker
            }
        }"#;
    model(source);
    let fail = crate::rejected(&source.replace("else {11u32}", "else {9u32}"));
    assert!(fail.contains("ensures"), "{fail}");

    // Outside a binding the specification marker is still unavailable
    // as an executable expression.
    let fail = error("#[contractimpl] impl Test { pub fn bad()->u32 { result } }");
    assert!(fail.contains("specification"), "{fail}");
}
