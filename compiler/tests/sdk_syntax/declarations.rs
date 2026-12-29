use crate::{contract, error, model};
use rattle_soroban::{client, compile_unverified, interface};

#[test]
fn an_environment_is_supplied_by_the_host_and_private_methods_stay_private() {
    let source = contract(
        r#"
        impl Test { fn height(ctx: &Env) -> u32 { ctx.ledger().sequence() } }
        #[contractimpl] impl Test {
            pub fn read(e:Env)->u32 { Self::height(&e) }
        }
        #[contractimpl] impl Test {
            pub fn plus(e:&Env, n:u32)->u32 { Test::height(e)+n }
        }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    let spec = interface(&wasm, "Ledger").unwrap().source;
    assert!(spec.contains("fn read() -> u32;"));
    assert!(spec.contains("fn plus(n: u32) -> u32;"));
    assert!(!spec.contains("height"));
    assert!(!client(&wasm, "Probe").unwrap().contains("Env"));
}

#[test]
fn a_contract_can_follow_its_implementation() {
    let source = r#"#![no_std]
use soroban_sdk::{contract,contractimpl, Env};
#[contractimpl] impl Late {pub fn hi(env: Env)->u32 {env.ledger().sequence()}}
#[contract] pub struct Late;"#;
    let wasm = compile_unverified(source).unwrap().wasm;
    assert!(client(&wasm, "Height").unwrap().contains("fn hi() -> u32;"));
}

#[test]
fn contract_methods_accept_private_free_helpers() {
    let proof = model(
        r#"fn twice(e: &Env)->u32 {e.ledger().sequence()*2}
    #[contractimpl] impl Test{
        pub fn double(e:Env)->u32 ensures {result == e.ledger().sequence()*2} {twice(&e)}
    }"#,
    );
    assert!(proof.contains("double"));
}

#[test]
fn an_implementation_must_belong_to_the_contract() {
    assert!(error("#[contractimpl] impl Other {pub fn f(){}}").contains("impl Other must match"));
}

#[test]
fn several_contracts_can_share_one_module_with_separate_clients() {
    let both = r#"
        #[contract] struct Other;
        impl Other { fn double(n:u32)->u32{n+n} }
        #[contractimpl] impl Other {
             pub fn twice(n:u32)->u32 ensures {result==n+n} { Self::double(n) }
        }
        #[contractimpl] impl Test {
             pub fn local(n:u32)->u32 ensures {result==n+n} {Other::twice(n)}
        }"#;
    model(both);
    let request = r#"#[contractimpl]impl Test {
            pub fn call(e:Env,id:Address,n:u32)->u32{OtherClient::new(&e,&id).twice(&n)}
        }"#;
    let api = format!("{both}{request}");
    compile_unverified(&contract(&api)).unwrap();
    for invalid in [
        api.replace("OtherClient", "TestClient"),
        api.replace(").twice", ").local"),
        api.replace("Other::twice(n)", "Self::twice(n)"),
        api.replace("Self::double(n)", "Test::double(n)"),
    ] {
        assert!(
            compile_unverified(&contract(&invalid)).is_err(),
            "{invalid}"
        );
    }
    let same = both.replace("pub fn local", "pub fn twice");
    assert!(error(&same).contains("duplicate"));
}

#[test]
fn client_traits_keep_their_signatures_when_implemented_locally() {
    let src = r#"
        #[contractclient(name="PriceClient")]pub trait Price {fn quote(quantity:u32)->u32;}
        #[contractimpl]impl Price for Test{
            fn quote(n:u32)->u32 ensures {result==n+1}{n+1}
        }"#;
    model(src);
    assert!(error(&src.replace("quantity:u32", "quantity:i32")).contains("does not match"));
    assert!(
        error(&src.replace("contractimpl]", "contractimpl(contracttrait)]"))
            .contains("default exports")
    );
}

#[test]
fn contract_instances_are_unit_structs() {
    assert!(error("#[contract] struct Other { value: u32 }").contains("unit struct"));
}

#[test]
fn a_plain_impl_may_not_accidentally_export_a_public_method() {
    assert!(error("impl Test {pub fn hidden(){}}").contains("public contract methods need"));
}

#[test]
fn implementation_attributes_cannot_be_silently_ignored() {
    assert!(error("#[unused] impl Test {pub fn f(){}}").contains("expected #[contractimpl]"));
}

#[test]
fn a_method_cannot_redeclare_the_contract() {
    assert!(
        error("#[contractimpl] impl Test { #[contract] pub fn pay(){} }")
            .contains("put #[contract] on the contract struct")
    );
}

#[test]
fn legacy_exports_cannot_append_methods_to_a_struct_contract() {
    assert!(error("#[contract] pub fn surprise(){}").contains("every export inside"));
}

#[test]
fn env_cannot_occupy_a_wire_argument_position() {
    assert!(
        error("#[contractimpl] impl Test {pub fn pay(n:u32,e:Env){} }")
            .contains("Env must be the first")
    );
}

#[test]
fn env_cannot_be_destructured() {
    assert!(error("#[contractimpl] impl Test {pub fn pay((e,):Env){} }")
        .contains("give the environment parameter a name"));
}

#[test]
fn env_cannot_be_reassigned() {
    assert!(
        error("#[contractimpl] impl Test {pub fn pay(mut e:Env){} }")
            .contains("immutable Env binding")
    );
}

#[test]
fn consecutive_parameters_cannot_shadow_env() {
    assert!(
        error("#[contractimpl] impl Test {pub fn pay(e:Env,e:u32){} }")
            .contains("reserved local e")
    );
}

#[test]
fn self_calls_must_pass_the_actual_environment() {
    assert!(error("impl Test{fn helper(e:&Env){}} #[contractimpl] impl Test{pub fn f(e:Env){ Self::helper(&7); }}").contains("expected the contract's Env"));
}

#[test]
fn custom_crates_are_not_silently_treated_as_sdk_imports() {
    assert!(error("use foreign::Env;").contains("expected a function"));
}

#[test]
fn unsupported_sdk_imports_are_rejected() {
    assert!(error("use soroban_sdk::RustOnly;").contains("expected a function"));
}

#[test]
fn arbitrary_derive_macros_do_not_run() {
    assert!(error("#[contracttype] #[derive(Serialize)] enum Key {X}")
        .contains("unsupported derive Serialize"));
}

#[test]
fn contract_types_can_derive_common_value_traits() {
    let source=contract("#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd,Hash)] #[contracttype] enum State {Ready} #[contractimpl] impl Test { pub fn state() -> State { State::Ready } }");
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(interface(&wasm, "StateApi")
        .unwrap()
        .source
        .contains("enum State"));
}

#[test]
fn a_client_alias_has_to_be_an_identifier() {
    assert!(
        error(r#"#[contractclient(name = "Paid?")] trait Pay { fn pay(); }"#)
            .contains("invalid client name")
    );
}

#[test]
fn unknown_client_options_are_rejected() {
    assert!(
        error(r#"#[contractclient(rename = "Paid")] trait Pay { fn pay(); }"#)
            .contains("expected #[contractclient(name")
    );
}

#[test]
fn a_client_cannot_repeat_its_name() {
    assert!(
        error(r#"#[contractclient(name="A",name="B")] trait Pay { fn pay(); }"#)
            .contains("expected #[contractclient(name")
    );
}

#[test]
fn malformed_derive_syntax_is_not_an_ignored_attribute() {
    assert!(error("#[contracttype] #[derive(Debug = true)] enum State{Ok}").contains("expected"));
}

#[test]
fn alias_imports_do_not_install_unrecognized_names() {
    assert!(error("use soroban_sdk::Unknown as Env;").contains("expected a function"));
}

#[test]
fn a_type_with_an_unsupported_repr_is_rejected() {
    let msg = error("#[contracttype] #[repr(u64)] enum State {Done=1}");
    assert!(msg.contains("unexpected additional attribute"), "{msg}");
}

#[test]
fn an_integer_enum_can_declare_its_representation() {
    let source=contract("#[contracttype] #[repr(u32)] enum State {Done=1} #[contractimpl] impl Test {pub fn done()->State {State::Done}}");
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(interface(&wasm, "Example").unwrap().source.contains("Done"));
}

#[test]
fn a_keyword_cannot_become_the_name_of_an_imported_interface() {
    let source = contract("#[contractimpl] impl Test {pub fn greet() {}}");
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(interface(&wasm, "trait")
        .err()
        .unwrap()
        .contains("expected identifier"));
}

#[test]
fn total_can_mark_a_private_helper() {
    let proof=model("impl Test { #[total] fn one()->u32{1} } #[contractimpl] impl Test {pub fn get()->u32 ensures { result==1 } {Self::one()}}");
    assert!(proof.contains("get"));
}

#[test]
fn values_cannot_replace_attribute_options() {
    assert!(error("#[contractimpl = false] impl Test {pub fn f(){}}")
        .contains("unsupported Soroban attribute options"));
}

#[test]
fn no_std_takes_no_unrecognized_arguments() {
    let result = compile_unverified(
        "#![no_std(foo)] #[contract] pub struct X; #[contractimpl] impl X {pub fn hi(){}}",
    );
    assert!(result.err().unwrap().contains("start the file"));
}

#[test]
fn the_soroban_marker_cannot_silently_disable_checks() {
    let result=compile_unverified("#![dialect(Rust)] #![soroban(unsafe)] #[contract] pub struct X; #[contractimpl] impl X {pub fn hi(){}}");
    assert!(result.err().unwrap().contains("start the file"));
}

#[test]
fn client_aliases_cannot_merge_unrelated_traits() {
    let msg = error(
        r#"
        #[contractclient(name="Payments")] trait A {fn pay();}
        #[contractclient(name="Payments")] trait B {fn cancel();}
    "#,
    );
    assert!(msg.contains("duplicate client name Payments"), "{msg}");
}

#[test]
fn a_wildcard_environment_parameter_is_omitted_from_the_wire_signature() {
    let a = model(
        "#[contractimpl] impl Test {pub fn read(_: Env, n: u32) -> u32 ensures {result == n} {n} }",
    );
    let b =
        model("#[contractimpl] impl Test {pub fn read(n: u32) -> u32 ensures {result == n} {n} }");
    assert_eq!(a, b);
}

#[test]
fn a_wildcard_environment_binds_no_ordinary_local() {
    assert!(error("#[contractimpl] impl Test {pub fn who(_: Env) -> Address { env.current_contract_address() } }").contains("env"));
}

#[test]
fn a_numeric_method_and_argument_have_separate_type_and_value_namespaces() {
    model("#[contractimpl] impl Test {pub fn i128(_: Env, i128: i128) -> i128 ensures {result == i128} {i128} }");
}

#[test]
fn a_private_helper_can_take_an_immutable_address_reference() {
    model("fn approve(addr: &Address) { addr.require_auth(); } #[contractimpl] impl Test {pub fn pay(user:Address) requires_auth {user} {approve(&user);} }");
}

#[test]
fn a_private_helper_can_update_an_address_without_exposing_a_wire_reference() {
    model("fn edit(addr:&mut Address,replacement:Address){*addr=replacement;} #[contractimpl]impl Test{pub fn change(a:Address,b:Address)->Address ensures{result==b}{let mut addr=a;edit(&mut addr,b);addr}}");
    assert!(
        error("#[contractimpl] impl Test {pub fn edit(addr:&mut Address) {} }")
            .contains("unsupported Soroban type")
    );
}

#[test]
fn a_reference_does_not_become_a_wire_type() {
    let source =
        "#[contractimpl] impl Test {pub fn pay(x:&u32)->u32 reads {} ensures {result==*x} {*x} }";
    let value = source.replace("&u32", "u32").replace("*x", "x");
    assert_eq!(model(source), model(&value));
    for sig in [
        "(x:&mut u32)",
        "(x:&&u32)",
        "(x:&'static u32)",
        "(x:&u32)->&u32",
    ] {
        let why = error(&format!(
            "#[contractimpl] impl Test {{pub fn pay{sig} {{}} }}"
        ));
        assert!(why.contains("unsupported Soroban type"), "{sig}: {why}");
    }
}

#[test]
fn a_lowercase_wide_method_keeps_the_sdk_type() {
    model("#[contractimpl] impl Test {pub fn u256(_: Env, x: U256) -> U256 ensures {result == x} {x} }");
}

#[test]
fn binding_attributes_reject_name_value_syntax() {
    let err = crate::error(
        r#"#[contractclient = "Calls"] pub trait Call { fn call(env:Env); }
    #[contractimpl] impl Test { pub fn run(){} }"#,
    );
    assert!(
        err.contains("unsupported Soroban attribute options"),
        "{err}"
    );
}

#[test]
fn associated_constants_keep_the_owner_and_never_escape_into_the_abi() {
    let body = r#"
        const LIMIT:u32=1;
        #[contract] pub struct Other;
        impl Other { pub const LIMIT:u32=5; }
        #[contractimpl] impl Test {
            pub fn total() -> u32
                ensures { result == 13 && result > Self::LIMIT }
            {
                let own = Self::LIMIT;
                assert_eq!(own, Test::LIMIT);
                own + Other::LIMIT + LIMIT
            }
        }
        #[contractimpl] impl Test {
            /// Local quota.
            pub const LIMIT:u32 = Self::BASE + 4;
            const BASE:u32 = 3;
        }
    "#;
    model(body);
    let bytes = compile_unverified(&contract(body)).unwrap().wasm;
    let spec = interface(&bytes, "Limits").unwrap().source;
    assert!(spec.contains("fn total()"));
    assert!(!spec.contains("LIMIT"));
    for (from, to, why) in [
        (
            "const BASE:u32 = 3",
            "const BASE:u32 = Self::LIMIT",
            "recursive constant",
        ),
        ("const BASE:u32 = 3", "const BASE:u32 = true", "expected"),
        ("pub const LIMIT:u32 =", "pub const BASE:u32 =", "duplicate"),
        (
            "const BASE:u32 =",
            "#[view] const BASE:u32 =",
            "concrete associated constant",
        ),
        (
            "const BASE:u32 =",
            "pub fn BASE(){} const BASE:u32 =",
            "duplicate associated item",
        ),
        ("Self::BASE + 4", "Other::BASE + 4", "Other::BASE"),
    ] {
        let msg = error(&body.replace(from, to));
        assert!(msg.contains(why), "{to}: {msg}");
    }
}

#[test]
fn qualified_account_uses_the_sdk_context_and_resolves_associated_types_in_any_order() {
    let account = r#"
        #[contracterror] enum Denied { Policy=1 }
        #[contractimpl] impl soroban_sdk::auth::CustomAccountInterface for Test {
            fn __check_auth(e:soroban_sdk::Env, digest:soroban_sdk::crypto::Hash<32>, sig:Self::Signature,
                            contexts:soroban_sdk::Vec<soroban_sdk::auth::Context>) -> Result<(),Self::Error> {
                let signed:Self::Signature=sig;
                if contexts.len()==0 || !signed { return Err(Self::Error::Policy); }
                Ok(())
            }
            /// Account signature.
            type Signature=bool;
            type Error=Denied;
        }
    "#;
    let bytes = compile_unverified(&contract(account)).unwrap().wasm;
    let imports = "use soroban_sdk::{auth::{Context,CustomAccountInterface},crypto::Hash};";
    let short = format!(
        "{imports}{}",
        account
            .replace("soroban_sdk::auth::", "")
            .replace("soroban_sdk::crypto::", "")
    );
    assert_eq!(compile_unverified(&contract(&short)).unwrap().wasm, bytes);
    // A second helper declaration sees the reserved method for raw
    // schemas but must never turn it into a callable client entry.
    let helpers = account.replace(
        "#[contractimpl]",
        r#"struct AuthSpec;
           #[contractspecfn(name="AuthSpec",export=false)]
           #[contractclient(name="AuthClient")]
           #[contractimpl]"#,
    );
    let mut raw = contract(&format!(
        r#"{helpers}
        #[contractimpl] impl Test {{
            pub fn describe(e:Env)->Bytes {{Bytes::from_slice(&e,&AuthSpec::spec_xdr___check_auth())}}
        }}"#
    ));
    raw.insert_str(0, "#![crate_name=\"wallet\"]\n");
    assert_eq!(
        compile_unverified(&raw).unwrap().wasm,
        compile_unverified(&raw.replace("AuthSpec::", "Test::"))
            .unwrap()
            .wasm,
    );
    let forbidden = format!(
        r#"{helpers}
        #[contractimpl] impl Test {{
            pub fn invoke(e:Env, target:Address){{ AuthClient::new(&e,&target).__check_auth(); }}
        }}"#
    );
    assert!(error(&forbidden).contains("__check_auth"));
    for (from, to, why) in [
        ("crypto::Hash", "BytesN", "argument types"),
        ("auth::Context>", "auth::ContractContext>", "argument types"),
        (
            "type Error=Denied;",
            "type Error=Denied; fn __check_auth(){}",
            "single fn",
        ),
        ("fn __check_auth", "pub fn __check_auth", "single fn"),
        (
            "type Signature=bool;",
            "pub type Signature=bool;",
            "expected concrete",
        ),
        (
            "type Error=Denied;",
            "type Error<T>=Denied;",
            "expected concrete",
        ),
        (
            "type Signature=bool;",
            "type Signature=bool; type Signature=bool;",
            "once each",
        ),
        (
            "Result<(),Self::Error>",
            "Result<(),Error>",
            "declared Error",
        ),
    ] {
        let msg = error(&account.replace(from, to));
        assert!(msg.contains(why), "{to}: {msg}");
    }
}

#[test]
fn sdk_event_vector_arity_counts_data_and_topics_separately() {
    let fields = (0..13).map(|n| format!("n{n}:u32,")).collect::<String>();
    let source = format!(
        r#"#[contractevent(data_format="vec")]
            struct Many{{#[topic] id:u32, {fields}}}
            #[contractimpl] impl Test{{pub fn check() reads {{}} {{}}}}"#
    );
    model(&source);
    let large = source.replace("n0:u32,", "n0:u32,extra:u32,");
    assert!(error(&large).contains("at most 13 data fields"));
    model(&large.replace("\"vec\"", "\"map\""));
    let event = include_str!("../parity/eventmaps/contract.rt");
    let dense = compile_unverified(event).unwrap().wasm;
    assert_eq!(
        compile_unverified(&event.replace(r#"sparse = "false""#, "sparse = false"))
            .unwrap()
            .wasm,
        dense
    );
    let sparse = event.replace(r#"sparse = "false""#, r#"sparse = "true""#);
    assert_ne!(compile_unverified(&sparse).unwrap().wasm, dense);
    assert!(
        compile_unverified(&event.replace(r#"sparse = "false""#, r#"sparse = "never""#)).is_err()
    );
}

#[test]
fn sdk_guest_macro_forms_keep_the_executable_bytes() {
    for (rust, rt) in [
        (
            include_str!("../parity/traits/lib.rs"),
            include_str!("../parity/traits/contract.rt"),
        ),
        (
            include_str!("../parity/account/lib.rs"),
            include_str!("../parity/account/contract.rt"),
        ),
        (
            include_str!("../parity/routing/lib.rs"),
            include_str!("../parity/routing/contract.rt"),
        ),
    ] {
        let annotated = rattle_soroban::compile(rt, true).unwrap();
        assert_eq!(annotated.wasm, compile_unverified(rust).unwrap().wasm);
        rattle_soroban::verifier::verify(
            &annotated.wasm,
            &annotated.checks.unwrap().contracts,
            None,
        )
        .unwrap();
    }
}

#[test]
fn sdk_executable_converts_to_and_from_values_without_exporting_internal_types() {
    let standalone = compile_unverified(
        "#![dialect(Rust)] #[contract] pub fn raw(a:Address)->Val { a.executable() }",
    )
    .unwrap()
    .wasm;
    assert!(!interface(&standalone, "Direct")
        .unwrap()
        .source
        .contains("Executable"));
    let source = contract(
        r#"
        use soroban_sdk::{Executable,TryFromVal,FromVal,IntoVal};
        #[contractimpl] impl Test {
            pub fn borrowed(e: Env, raw: Val) -> Vec<Val> {
                let item: Executable = FromVal::from_val(&e, &raw);
                let reply = <Val as TryFromVal<Env, &Executable>>::try_from_val(&e, &&item);
                match reply {
                    Ok(out) => Vec::<Val>::from_array(&e,[out]),
                    Err(_) => Vec::new(&e),
                }
            }
            pub fn owned(e: Env, raw: Val) -> Vec<Val> {
                let item: Executable = FromVal::from_val(&e, &raw);
                let reply = <Val as TryFromVal<Env, Executable>>::try_from_val(&e, &item);
                match reply {
                    Ok(out) => Vec::<Val>::from_array(&e,[out]),
                    Err(_) => Vec::new(&e),
                }
            }
            pub fn decode(e: Env, raw: Val) -> Vec<Val> {
                let reply = <Executable as TryFromVal<Env, Val>>::try_from_val(&e, &raw);
                match reply {
                    Ok(out) => Vec::<Val>::from_array(&e,[out.into_val(&e)]),
                    Err(_) => Vec::new(&e),
                }
            }
        }
    "#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    let spec = interface(&wasm, "Inspect").unwrap().source;
    assert!(!spec.contains("Executable"), "{spec}");
    let without = contract("#[contractimpl] impl Test {pub fn f(n:u32)->u32{n}}");
    assert_eq!(
        compile_unverified(&without).unwrap().wasm,
        compile_unverified(&without.replace(
            "#[contractimpl]",
            "use soroban_sdk::Executable; #[contractimpl]"
        ))
        .unwrap()
        .wasm,
    );
}

#[test]
fn sdk_address_executable_and_deployment_executable_are_distinct_unions() {
    let source = contract(
        r#"
        use soroban_sdk::auth::ContractExecutable;
        use soroban_sdk::Executable as Runtime;
        #[contractimpl] impl Test {
            pub fn read(a: Address) -> Option<Runtime> { a.executable() }
            pub fn schema(e: Env) -> Bytes { Bytes::from_slice(&e,&Self::spec_xdr_read()) }
            pub fn pair(a: Runtime, b: ContractExecutable) -> (Runtime, ContractExecutable) { (a,b) }
            pub fn accept(v: soroban_sdk::Executable) -> u32 {
                match v {
                    Runtime::Wasm(_) => 1,
                    Runtime::StellarAsset => 2,
                    Runtime::Account => 3,
                }
            }
        }
    "#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    let spec = interface(&wasm, "Inspect").unwrap().source;
    for item in [
        "enum Executable",
        "StellarAsset",
        "Account",
        "enum ContractExecutable",
        "ExternalRef",
    ] {
        assert!(spec.contains(item), "{spec}");
    }
    let path = b"::soroban_sdk::address::Executable";
    assert!(wasm.windows(path.len()).any(|w| w == path));
    let wrong = source.replace("(a,b)", "(b,a)");
    assert!(compile_unverified(&wrong).is_err());
    model("#[contractimpl] impl Test {pub fn inspect(a:Address)->bool reads{} {a.executable().is_some()}}");
    model("#[contractimpl] impl Test {pub fn read(a:Address)->Option<Executable> reads{} {let code=a.executable();code}}");
}

#[test]
fn account_inputs_and_results_compare_rust_aliases_before_wire_lowering() {
    let body = r#"
        use soroban_sdk::{auth::{Context, CustomAccountInterface}, crypto::Hash};
        #[contracterror] pub enum Denied { Missing = 7 }
        #[contractimpl] impl CustomAccountInterface for Test {
            type Signature = Signing;
            type Error = Policy;
            fn __check_auth(e: Env, digest: Payload, s: bool, c: Checks) -> Outcome {
                if s { Ok(()) } else { Err(Denied::Missing) }
            }
        }
        type Payload = Digest;
        type Digest = Hash<32>;
        type Checks = Vec<Context>;
        type Signing = Confirmation;
        type Confirmation = bool;
        type Policy = Denied;
        type Outcome = Result<(),Denied>;
    "#;
    let canonical = body
        .replace(
            "digest: Payload, s: bool, c: Checks",
            "digest: Hash<32>, s: Self::Signature, c: Vec<Context>",
        )
        .replace("-> Outcome", "-> Result<(),Self::Error>");
    let compile = |source| compile_unverified(&contract(source)).unwrap().wasm;
    assert_eq!(compile(body), compile(&canonical));
    for (from, to, why) in [
        ("e: Env", "e: &Env", "argument types"),
        ("Digest = Hash<32>", "Digest = BytesN<32>", "argument types"),
        ("Digest = Hash<32>", "Digest = Hash<31>", "argument types"),
        (
            "Confirmation = bool",
            "Confirmation = &bool",
            "argument types",
        ),
        ("Confirmation = bool", "Confirmation = Signing", "recursive"),
        (
            "Checks = Vec<Context>",
            "Checks = Vec<ContractContext>",
            "argument types",
        ),
        (
            "Outcome = Result<(),Denied>",
            "Outcome = Result<(),Error>",
            "declared Error",
        ),
    ] {
        let diagnostic = error(&body.replace(from, to));
        assert!(diagnostic.contains(why), "{to}: {diagnostic}");
    }

    let check = "fn allowed(d:&Payload, s:bool)->bool { s }";
    let with_helper = format!(
        "{check}{}",
        body.replace("if s {", "if allowed(&digest, s) {")
    );
    compile(&with_helper);
    let exposed = format!("{body} #[contractimpl] impl Test {{pub fn expose(d: Payload) {{}}}}");
    assert!(error(&exposed).contains("invalid type parameters for Hash"));
    let untrusted = format!("{with_helper} #[contractimpl] impl Test {{pub fn expose(d: BytesN<32>) -> bool {{allowed(&d,true)}}}}");
    assert!(error(&untrusted).contains("expects a digest"));
    let unrelated =
        "type Payload=unrelated::Hash<32>; #[contractimpl] impl Test { pub fn check(){} }";
    assert!(compile_unverified(&contract(unrelated)).is_err());
    assert!(
        error("type Cycle = Cycle; #[contractimpl] impl Test { pub fn ok(){} }")
            .contains("recursive")
    );
}

#[test]
fn root_deployment_types_and_fully_qualified_auth_need_no_side_imports() {
    let source = r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,ContractExecutable as Artifact,Bytes,Env};
        #[contract] pub struct Factory;
        #[contractimpl] impl Factory {
            pub fn pass(code:Artifact) -> Artifact { code }
            pub fn check(c:soroban_sdk::auth::ContractContext) -> soroban_sdk::auth::ContractContext { c }
            pub fn raw(e:Env)->Bytes { Bytes::from_slice(&e, &Self::spec_xdr_pass()) }
            pub fn auth(e:Env)->Bytes { Bytes::from_slice(&e, &Self::spec_xdr_check()) }
        }
    "#;
    let wasm = compile_unverified(source).unwrap().wasm;
    let api = interface(&wasm, "Read").unwrap().source;
    for name in [
        "enum ContractExecutable",
        "struct ContractExecutableRef",
        "struct ContractContext",
    ] {
        assert!(api.contains(name), "{api}");
    }
    assert!(!api.contains("enum Context"), "{api}");
    for path in [
        "::soroban_sdk::ContractExecutable",
        "::soroban_sdk::auth::ContractContext",
    ] {
        assert!(
            wasm.windows(path.len()).any(|w| w == path.as_bytes()),
            "{path}"
        );
    }
    let alias = source
        .replace(
            "ContractExecutable as Artifact",
            "auth::ContractExecutable as Artifact, auth as account",
        )
        .replace(
            "soroban_sdk::auth::ContractContext",
            "account::ContractContext",
        );
    let glob = source
        .replace("ContractExecutable as Artifact,Bytes,Env", "*")
        .replace("Artifact", "ContractExecutable")
        .replace(
            "soroban_sdk::auth::ContractContext",
            "auth::ContractContext",
        );
    for equivalent in [alias, glob] {
        assert_eq!(compile_unverified(&equivalent).unwrap().wasm, wasm);
    }
}

#[test]
fn sdk_auth_getters_and_unrelated_types_do_not_capture_local_shadows() {
    let raw = r#"
        use soroban_sdk::auth::Context as Auth;
        use soroban_sdk::ContractExecutable as Code;
        #[contracttype] pub struct Context { pub x:u32 }
        #[contracttype] pub struct ContractExecutable { pub y:bool }
        #[contractimpl] impl Test {
            pub fn pass(c:Context, v:ContractExecutable) -> (Context,ContractExecutable) { (c,v) }
            pub fn other(c:soroban_sdk::auth::ContractContext)->Symbol { c.fn_name }
            pub fn sdk(e:Env)->Bytes { Bytes::from_slice(&e,&Auth::spec_xdr()) }
            pub fn code(e:Env)->Bytes { Bytes::from_slice(&e,&Code::spec_xdr()) }
            pub fn local(e:Env)->Bytes { Bytes::from_slice(&e,&Context::spec_xdr()) }
            pub fn user(e:Env)->Bytes { Bytes::from_slice(&e,&ContractExecutable::spec_xdr()) }
        }
    "#;
    let mut source = contract(raw);
    source.insert_str(0, "#![crate_name=\"shop\"]\n");
    let bytes = compile_unverified(&source).unwrap().wasm;
    for path in [
        "::shop::Context",
        "::shop::ContractExecutable",
        "::soroban_sdk::auth::Context",
        "::soroban_sdk::ContractExecutable",
    ] {
        assert!(
            bytes.windows(path.len()).any(|w| w == path.as_bytes()),
            "{path}"
        );
    }
    // A single flattened ABI cannot publish two incompatible definitions
    // of the same wire name. Never lower the SDK path to the other layout.
    for (name, path) in [
        ("Context", "soroban_sdk::auth::Context"),
        ("ContractExecutable", "soroban_sdk::ContractExecutable"),
    ] {
        let conflict = format!(
            "#[contracttype] pub enum {name} {{ Local }} #[contractimpl] impl Test {{ pub fn echo(v:{path})->{path}{{v}} }}"
        );
        let diagnostic = error(&conflict);
        assert!(
            diagnostic.contains("duplicate") && diagnostic.contains(name),
            "{diagnostic}"
        );
    }
}

#[test]
fn recursive_sdk_auth_dependencies_are_available_from_just_the_root_type() {
    let source = contract(
        r#"
        #[contractimpl] impl Test {
            pub fn echo(value:soroban_sdk::auth::InvokerContractAuthEntry)->soroban_sdk::auth::InvokerContractAuthEntry { value }
        }
    "#,
    );
    let bytes = compile_unverified(&source).unwrap().wasm;
    let api = interface(&bytes, "Read").unwrap().source;
    for name in [
        "SubContractInvocation",
        "ContractContext",
        "CreateContractHostFnContext",
        "ContractExecutableRef",
    ] {
        assert!(api.contains(name), "{api}");
    }
}

#[test]
fn sdk_executable_imports_do_not_capture_a_contract_local_shadow() {
    let mut source = contract(
        r#"
        use soroban_sdk::Executable as SdkExecutable;
        #[contracttype] pub enum Executable { Local(u32) }
        #[contractimpl] impl Test {
            pub fn local(n:u32)->Executable { Executable::Local(n) }
            pub fn present(a:Address)->bool { a.executable().is_some() }
            pub fn sdk(e:Env)->Bytes {Bytes::from_slice(&e,&SdkExecutable::spec_xdr())}
            pub fn user(e:Env)->Bytes {Bytes::from_slice(&e,&Executable::spec_xdr())}
        }
    "#,
    );
    source.insert_str(0, "#![crate_name=\"local\"]\n");
    let bytes = compile_unverified(&source).unwrap().wasm;
    let spec = interface(&bytes, "Local").unwrap().source;
    assert!(
        spec.contains("Local(u32)") && !spec.contains("StellarAsset"),
        "{spec}"
    );
    for path in ["::soroban_sdk::address::Executable", "::local::Executable"] {
        assert!(
            bytes.windows(path.len()).any(|w| w == path.as_bytes()),
            "{path}"
        );
    }
    let wrong = source.replace(
        "pub fn present(a:Address)->bool { a.executable().is_some() }",
        "pub fn read(a:Address)->Option<Executable> { a.executable() }",
    );
    assert!(compile_unverified(&wrong).is_err());
}

// Keep the guest crate usable as a native test module. Only the explicit
// production-Wasm predicates carry over to the direct compiler.
#[test]
fn only_known_soroban_target_predicates_enable_the_guest_crate_header() {
    let root="#![no_std]\n#[contract]pub struct Guest; #[contractimpl]impl Guest{pub fn price(n:u32)->u32 reads {} ensures {result==n} {n}}";
    let plain = rattle_soroban::compile(root, true).unwrap();
    let guest = |arg: &str| root.replace("no_std", &format!("cfg_attr({arg})"));
    for arg in [
        "not(test), no_std",
        r#"target_arch="wasm32", no_std"#,
        r#"target_family = "wasm", no_std,"#,
    ] {
        let built = rattle_soroban::compile(&guest(arg), true).unwrap();
        assert_eq!(built.wasm, plain.wasm, "{arg}");
    }
    for arg in [
        "test,no_std",
        "not(debug_assertions),no_std",
        "not(test, test),no_std",
        r#"target_arch="aarch64", no_std"#,
        r#"feature="extra", no_std"#,
        "target_arch=32,no_std",
        "not(test),no_std,allow(unused)",
        "not(test),test",
        "not(test),no_std(x)",
        "not(test)",
        "not(test),=no_std",
    ] {
        assert!(compile_unverified(&guest(arg)).is_err(), "{arg}");
    }
}

#[test]
fn native_roster_module_has_the_same_soroban_interface_as_the_production_crate() {
    let guest = include_str!("../../../examples/roster/lib.rs");
    let plain = guest.replace("cfg_attr(not(test), no_std)", "no_std");
    assert_ne!(guest, plain);
    let bytes = compile_unverified(guest).unwrap().wasm;
    assert_eq!(bytes, compile_unverified(&plain).unwrap().wasm);
    let api = interface(&bytes, "Tickets").unwrap().source;
    for method in ["locate", "typed", "fingerprint"] {
        assert!(api.contains(&format!("fn {method}(")), "{api}");
    }
}
