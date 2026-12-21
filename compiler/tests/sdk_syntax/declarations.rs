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
fn a_second_contract_struct_is_rejected() {
    assert!(error("#[contract] struct Other;").contains("one contract struct"));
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
    assert!(error("use soroban_sdk::Env as Wrong;").contains("expected a function"));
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
fn a_private_helper_cannot_take_mutable_references() {
    assert!(error("fn edit(addr: &mut Address) {}").contains("unsupported Soroban type"));
}

#[test]
fn a_reference_does_not_become_a_wire_type() {
    assert!(error("#[contractimpl] impl Test {pub fn pay(x:&u32) {} }")
        .contains("unsupported Soroban type"));
}

#[test]
fn a_lowercase_wide_method_keeps_the_sdk_type() {
    model("#[contractimpl] impl Test {pub fn u256(_: Env, x: U256) -> U256 ensures {result == x} {x} }");
}
