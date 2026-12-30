//! Soroban SDK generated schema constants and crate-qualified types.

use crate::{diagnostic, model};
use rattle_soroban::compile_unverified;

#[test]
fn paired_schema_sources_are_accepted_by_the_same_frontend() {
    let plain =
        compile_unverified(&crate::plain(include_str!("../parity/schemas/contract.rt"))).unwrap();
    let annotated = compile_unverified(include_str!("../parity/schemas/contract.rt")).unwrap();
    assert_eq!(plain.wasm, annotated.wasm);
}

#[test]
fn generated_bytes_are_real_local_arrays() {
    model(
        r#"
        #![crate_name="market"]
        #[contracttype] pub struct Price { value:u32 }
        #[contract] pub struct C;
        #[contractimpl] impl C{
            pub fn value(n:u32)->u32 ensures{result==n}{n}
            pub fn inspect()->bool ensures{result}{
                let entry=Self::spec_xdr_value();
                let schema=Price::spec_xdr();
                entry[3]==0 && entry.len()>4 && schema[3]==1 && schema.len()>4
            }
        }
    "#,
    );
    let message = diagnostic(
        "#[contracttype]pub struct Price{n:u32} #[contract]pub fn run(){let spec=Price::spec_xdr();}",
    );
    assert!(message.contains("crate_name"), "{message}");
}

fn contains_paths(source: &str, names: &[&str]) {
    let wasm = compile_unverified(source).unwrap().wasm;
    for path in names {
        assert!(
            wasm.windows(path.len()).any(|w| w == path.as_bytes()),
            "{path}"
        );
    }
}

#[test]
fn aliases_and_nested_spec_containers_retain_the_defining_type_name() {
    contains_paths(
        r#"#![no_std]
        #![crate_name="bid_book"]
        use soroban_sdk::{Bytes,Env,Vec,Map};
        mod state {
            #[contracttype] pub struct Price(pub u32);
            #[contracttype] pub enum Phase { Open = 2, Closed = 1 }
        }
        use state::{Phase,Price};
        type Winner=Phase;
        #[contracterror] pub enum Fault { Absent=3 }
        #[contract] pub struct C;
        #[contractimpl] impl C{
            pub fn settle(v:Map<Phase,Vec<Option<(Price,u32)>>>)->Result<Price,Fault> {
                Err(Fault::Absent)
            }
            pub fn contract(e:Env)->Bytes {
                Bytes::from_slice(&e,&Self::spec_xdr_settle())
            }
            pub fn phase(e:Env)->Bytes {
                Bytes::from_slice(&e,&Winner::spec_xdr())
            }
        }
    "#,
        &[
            "::bid_book::state::Price",
            "::bid_book::state::Phase",
            "::bid_book::Fault",
        ],
    );
}

#[test]
fn sdk_imports_keep_their_own_qualified_paths_in_user_specs() {
    contains_paths(
        r#"#![no_std]
        use soroban_sdk::{Bytes,Env,ContractExecutable,auth::ContractContext};
        use soroban_token_sdk::metadata::TokenMetadata;
        use soroban_token_sdk::events::Burn;
        #[contract] pub struct C;
        #[contractimpl] impl C{
            pub fn check(v:ContractExecutable,c:ContractContext,t:TokenMetadata){}
            pub fn contract(e:Env)->Bytes {
                Bytes::from_slice(&e,&C::spec_xdr_check())
            }
            pub fn burn(e:Env)->Bytes {
                Bytes::from_slice(&e,&Burn::spec_xdr())
            }
        }
    "#,
        &[
            "::soroban_sdk::ContractExecutable",
            "::soroban_sdk::auth::ContractContext",
            "::soroban_token_sdk::metadata::TokenMetadata",
            "::soroban_token_sdk::events::Burn",
        ],
    );
}

#[test]
fn generated_getters_do_not_expose_unrelated_private_or_primitive_types() {
    for (call, why) in [
        ("Self::spec_xdr_ok(1)", "expects 0 arguments"),
        ("C::spec_xdr_hidden()", "spec_xdr_hidden"),
        ("D::spec_xdr_ok()", "spec_xdr_ok"),
        ("Alias::spec_xdr()", "spec_xdr"),
        ("Local::spec_xdr()", "spec_xdr"),
        ("C::spec_xdr_not_found()", "spec_xdr_not_found"),
        ("C::spec_xdrfoo()", "spec_xdrfoo"),
    ] {
        let src = format!(
            r#"
            #![crate_name="example"]
            type Alias=u32;
            struct Local {{ n:u32 }}
            #[contract] pub struct C;
            #[contractimpl] impl C{{
                fn hidden(){{}}
                pub fn ok(){{ let data = {call}; }}
            }}
        "#
        );
        let message = diagnostic(&src);
        assert!(message.contains(why), "{call}: {message}");
    }
}

#[test]
fn provenance_rejects_ambiguous_malformed_and_overlong_paths() {
    for attr in [
        "#![crate_name]",
        "#![crate_name=7]",
        "#![crate_name=\"a-b\"]",
        "#![crate_name=\"\"]",
        "#![crate_name=\"a\"] #![crate_name=\"b\"]",
    ] {
        let message = diagnostic(&format!("{attr} #[contract]pub fn run(){{}}"));
        assert!(message.contains("crate_name"), "{message}");
    }
    let msg = diagnostic(&format!(
        r#"#![crate_name="{}"]
        #[contracttype] pub struct Price{{n:u32}}
        #[contract]pub fn run(){{let data=Price::spec_xdr();}}"#,
        "x".repeat(1024)
    ));
    assert!(msg.contains("1024-byte limit"), "{msg}");
    for id in ["other", "__rattle_dep", "__rattle_depABC"] {
        let msg = diagnostic(&format!(
            r#"mod {id} {{ #![crate_name="fake"] }}
            #[contract]pub fn run(){{}}"#
        ));
        assert!(msg.contains("module attribute"), "{msg}");
    }
}

#[test]
fn schema_constants_store_fixed_arrays_and_reject_mismatched_lengths() {
    let body = r#"
        #![crate_name="market"]
        use soroban_sdk::auth::Context;
        #[contracttype] pub struct Price { pub n:u32 }
        const DATA: [u8;52] = Price::spec_xdr();
        const FN: [u8;24] = Auction::spec_xdr_hook();
        const AUTH:[u8;704] = Context::spec_xdr();
        #[contract] pub struct Auction;
        #[contractimpl] impl Auction{
            pub fn hook() reads{} {}
            pub fn check()->bool ensures{result}{
                DATA[3]==1 && FN[3]==0 && AUTH[3]==2 &&
                Self::spec_xdr_hook().len()==24 && Context::spec_xdr()[3]==2
            }
        }
    "#;
    model(body);
    for (length, bad) in [("52", "53"), ("24", "23"), ("704", "705")] {
        let msg = diagnostic(&body.replace(length, bad));
        assert!(
            msg.contains("expected") || msg.contains("Expected"),
            "{msg}"
        );
    }
}

#[test]
fn a_local_type_can_shadow_an_sdk_getter_without_importing_its_schema() {
    let text = r#"#![no_std]
        #![crate_name="orders"]
        use soroban_sdk::{Bytes,Env};
        #[contracttype] pub struct Context { pub order:u32 }
        #[contract] pub struct C;
        #[contractimpl] impl C {
            pub fn context(e:Env)->Bytes { Bytes::from_slice(&e,&Context::spec_xdr()) }
        }
    "#;
    contains_paths(text, &["::orders::Context"]);
}

#[test]
fn schema_bytes_for_reserved_sdk_hooks_are_readable_without_invoking_the_hook() {
    contains_paths(
        r#"#![no_std]
        use soroban_sdk::{Bytes,Env};
        #[contract] pub struct Auction;
        #[contractimpl] impl Auction{
            pub fn __constructor(_lot:u32) {}
            pub fn schema(e:Env)->Bytes {
                Bytes::from_slice(&e,&Self::spec_xdr___constructor())
            }
        }
    "#,
        &["__constructor", "lot"],
    );
}
