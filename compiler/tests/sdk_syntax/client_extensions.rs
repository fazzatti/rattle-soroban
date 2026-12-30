//! SDK 30.1 allows additional signatures on an existing generated Rust
//! type. The wire method, address and argument list remain proof inputs.
use crate::{contract, error, model, rejected};
use rattle_soroban::{compile_unverified, interface};

#[test]
fn associated_service_metadata_does_not_become_generated_methods_or_exports() {
    let source = r#"
        #[contractargs(name="QuoteArgs")]
        #[contractclient(name="Quotes")]
        pub trait Rates {
            type Revision;
            const SCALE:u32 = 100;
            const NETWORK:u32;
            fn quote(e:&Env, n:u32) -> u32;
        }
        #[contractimpl] impl Test {
            pub fn read(e:Env, to:Address, n:u32) -> u32
                calls { Quotes::new(&e,&to).quote(&n) }
                ensures { result == response(0) }
            {
                let args = QuoteArgs::quote(&n);
                Quotes::new(&e,&to).quote(args.0)
            }
        }"#;
    model(source);
    let direct = source
        .replace("type Revision;", "")
        .replace("const SCALE:u32 = 100;", "")
        .replace("const NETWORK:u32;", "");
    let guest = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    assert_eq!(guest(source), guest(&direct));
    assert!(
        rejected(&source.replace("QuoteArgs::quote(&n)", "QuoteArgs::quote(&0u32)"))
            .contains("call")
    );
    for invalid in [
        source.replace("QuoteArgs::quote", "QuoteArgs::SCALE"),
        source.replace(".quote(args.0)", ".NETWORK(args.0)"),
        source.replace(".quote(args.0)", ".Revision(args.0)"),
    ] {
        assert!(!error(&invalid).is_empty());
    }
}

#[test]
fn implementing_a_service_still_requires_its_local_associated_items() {
    let source = r#"
        #[contractclient(name="Remote")]
        pub trait Rate {
            type Version;
            const SCALE:u32=100;
            fn amount(n:u32)->u32;
        }
        #[contractimpl] impl Rate for Test {
            type Version=u32;
            fn amount(n:u32)->u32 ensures {result==n} {n}
        }"#;
    model(source);
    model(&source.replace("contractclient", "contractargs"));
    for (from, to, reason) in [
        ("type Version=u32;", "", "missing associated type"),
        ("type Version;", "", "unknown associated type"),
        (
            "const SCALE:u32=100;",
            "const SCALE:u32;",
            "associated constant",
        ),
        (
            "type Version;",
            "type Version; type Version;",
            "duplicate service trait member",
        ),
        (
            "const SCALE:u32=100;",
            "const amount:u32=100;",
            "duplicate service trait member",
        ),
        (
            "type Version;",
            "type Version=u32;",
            "unique method signatures",
        ),
    ] {
        let message = error(&source.replace(from, to));
        assert!(message.contains(reason), "{to}: {message}");
    }
}

#[test]
fn client_and_args_constants_have_their_own_implementation_context() {
    let source = r#"
        const LOT:u32=6;
        #[contractclient(name="Orders")]
        pub trait Rate {
            type Revision;
            const VERSION:Self::Revision;
            const SCALE:u32=100;
            fn scale()->u32 { Self::SCALE }
            fn version()->u32;
        }
        #[contractimpl] impl Rate for Test {
            type Revision=u32;
            const VERSION:u32=LOT+1;
            const SCALE:u32=LOT;
            fn version()->u32 ensures {result==Self::VERSION} { Self::VERSION }
        }
        #[contractimpl] impl Test {
            pub fn quote()->u32 ensures { result==13 } {
                Self::scale()+<Self as Rate>::VERSION
            }
        }"#;
    for attr in ["contractclient", "contractargs"] {
        let body = source.replace("contractclient", attr);
        model(&body);
        model(
            &body
                .replace("const SCALE:u32=LOT;", "")
                .replace("result==13", "result==107"),
        );
        assert!(error(&body.replace("VERSION:u32=LOT", "VERSION:u64=LOT"))
            .contains("type does not match associated constant"));
        assert!(
            error(&body.replace("const VERSION:u32=LOT+1;", "")).contains("associated constant")
        );
        assert!(rejected(&body.replace("result==13", "result==107")).contains("ensures"));
    }
}

#[test]
fn a_later_owner_supplies_the_constructor_and_keeps_call_order() {
    let source = r#"
        #[contractargs(name="Args", impl_only=true)]
        #[contractclient(name="Peer", impl_only=true)]
        pub trait Write { fn record(e: Env, x: u32) -> u32; }
        #[contractargs(name="Args", impl_only=false)]
        #[contractclient(name="Peer", impl_only=false)]
        pub trait Read { fn get(e: &Env) -> u32; }

        #[contractimpl] impl Test {
            pub fn round(e: Env, target: Address, other: Address, x: u32) -> (u32, u32)
                calls { Peer::new(&e,&target).record(&x), Peer::new(&e,&target).get() }
                ensures { result.0 == response(0) && result.1 == response(1) }
            {
                let client = Peer::new(&e,&target);
                let args = Args::record(&x);
                (client.record(args.0), client.get())
            }
        }"#;
    model(source);
    let wasm = compile_unverified(&contract(source)).unwrap().wasm;
    let api = interface(&wasm, "RoundApi").unwrap().source;
    assert!(api.contains("fn round"));
    assert!(!api.contains("fn record") && !api.contains("fn get"));
    for (from, to) in [
        (
            "let client = Peer::new(&e,&target)",
            "let client = Peer::new(&e,&other)",
        ),
        ("Args::record(&x)", "Args::record(&0u32)"),
        (
            "client.record(args.0), client.get()",
            "client.get(), client.record(args.0)",
        ),
    ] {
        let failure = rejected(&source.replace(from, to));
        assert!(failure.contains("Verification failed"), "{failure}");
        assert!(failure.contains("call"), "{failure}");
    }
}

#[test]
fn imported_aliases_extend_the_resolved_type_only() {
    let source = r#"
        mod base {
            use soroban_sdk::{contractclient, contractargs};
            #[contractargs(name="Args")]
            #[contractclient(name="Peer", crate_path=soroban_sdk)]
            pub trait Read { fn get() -> u32; }
        }
        mod extension {
            use crate::base::{Peer as Remote, Args as Pack};
            use soroban_sdk as sdk;
            #[sdk::contractargs(name="Pack", impl_only="true")]
            #[sdk::contractclient(name="Remote", impl_only, crate_path="sdk")]
            pub trait Write { fn credit(e: &sdk::Env, x: u32) -> u32; }
        }
        mod unrelated {
            use soroban_sdk::contractclient;
            #[contractclient(name="Peer")]
            pub trait Other { fn get() -> u32; }
        }
        use base::Peer as Active;
        #[contractimpl] impl Test {
            pub fn send(e: Env, to: Address, n: u32) -> u32
                calls { Active::new(&e,&to).credit(&n) }
                ensures { result == response(0) }
            {
                let args = base::Args::credit(&n);
                base::Peer::new(&e,&to).credit(args.0)
            }
        }"#;
    model(source);
    let msg = error(&source.replace("base::Peer::new", "unrelated::Peer::new"));
    assert!(msg.contains("credit"), "{msg}");
    let msg = error(&source.replace("Args::credit(&n)", "Args::credit(&true)"));
    assert!(msg.contains("expected U32, got Bool"), "{msg}");
}

#[test]
fn reexported_macro_names_resolve_before_indexing_the_services() {
    model(
        r#"
        mod macros {
            pub use soroban_sdk::{contractclient as client, contractargs as args};
        }
        mod base {
            #[client(name="RateClient")]
            #[args(name="RateArgs")]
            pub trait Spot { fn current() -> u32; }
            use crate::macros::{client,args};
        }
        mod more {
            use crate::base::{RateClient,RateArgs};
            #[crate::macros::client(name="RateClient", impl_only=true)]
            #[crate::macros::args(name="RateArgs", impl_only=true)]
            pub trait Rate { fn at(height: u32) -> u32; }
        }
        use base::{RateClient, RateArgs};
        #[contractimpl] impl Test {
            pub fn lookup(e: Env, target: Address, n: u32) -> u32
                calls { RateClient::new(&e,&target).at(&n) }
                ensures { result == response(0) }
            {
                let args = RateArgs::at(&n);
                RateClient::new(&e,&target).at(args.0)
            }
        }"#,
    );
}

#[test]
fn generated_contract_and_contracttrait_types_can_receive_methods() {
    model(
        r#"
        #[contracttrait]
        pub trait Price { fn spot(e: Env) -> u32; }
        #[contractargs(name="TestArgs", impl_only=true)]
        #[contractclient(name="TestClient", impl_only=true)]
        pub trait Archive { fn fetch(e: Env, key: u32) -> u32; }
        #[contractargs(name="PriceArgs", impl_only=true)]
        #[contractclient(name="PriceClient", impl_only=true)]
        pub trait Prices { fn quote(key: u32) -> u32; }

        #[contractimpl] impl Test {
            pub fn pair(e: Env, owner: Address, key: u32) -> (u32, u32)
                calls { TestClient::new(&e,&owner).fetch(&key), PriceClient::new(&e,&owner).quote(&key) }
                ensures { result.0 == response(0) && result.1 == response(1) }
            {
                let x = TestArgs::fetch(&key);
                let y = PriceArgs::quote(&key);
                (TestClient::new(&e,&owner).fetch(x.0), PriceClient::new(&e,&owner).quote(y.0))
            }
        }"#,
    );
}

#[test]
fn a_wire_name_with_a_try_prefix_has_its_own_fallible_form() {
    model(
        r#"
        #[contractclient(name="Peer")] pub trait Info { fn count() -> u32; }
        #[contractclient(name="Peer", impl_only=true)]
        pub trait Offer { fn try_offer(n: u32) -> u32; }
        #[contractimpl] impl Test {
            pub fn twice(e: Env, owner: Address, x: u32) -> (u32, bool)
                calls { Peer::new(&e,&owner).try_offer(&x), Peer::new(&e,&owner).try_try_offer(&x) }
                ensures { result.0 == response(0) }
            {
                let peer = Peer::new(&e,&owner);
                (peer.try_offer(&x), matches!(peer.try_try_offer(&x), Ok(Ok(_))))
            }
        }"#,
    );
}

#[test]
fn extensions_require_a_matching_existing_type_and_valid_metadata() {
    for (attrs, expected) in [
        (
            r#"#[contractclient(name="Missing",impl_only=true)]"#,
            "unknown impl_only target Missing",
        ),
        (
            r#"#[contractargs(name="TestClient",impl_only)]"#,
            "requires an existing contractargs type TestClient",
        ),
        (
            r#"#[contractclient(name="TestArgs",impl_only=true)]"#,
            "requires an existing contractclient type TestArgs",
        ),
        (
            r#"#[contractclient(name="Peer",crate_path="soroban_sdk::token")]"#,
            "crate_path must resolve to soroban_sdk",
        ),
        (
            r#"#[contractargs(name="Pack",crate_path="soroban_sdk")]"#,
            "expected #[contractargs",
        ),
        (
            r#"#[contractclient(impl_only=true)]"#,
            "give #[contractclient] a name",
        ),
        (
            r#"#[contractclient(name="Peer",impl_only=false,impl_only)]"#,
            "expected #[contractclient",
        ),
        (
            r#"#[contractclient(name="Peer",impl_only=1)]"#,
            "boolean literal",
        ),
        (
            r#"#[contractargs(name="Pack",impl_only="yes")]"#,
            "boolean literal",
        ),
        (
            r#"#[contractclient(name="Peer",crate_path="soroban_sdk",crate_path="soroban_sdk")]"#,
            "expected #[contractclient",
        ),
    ] {
        let msg = error(&format!("{attrs} trait Extension {{ fn quote(x:u32); }} #[contractimpl] impl Test {{ pub fn ok() {{}} }}"));
        assert!(msg.contains(expected), "{attrs} -> {msg}");
    }
}

#[test]
fn standalone_and_automatic_clients_reject_reserved_method_collisions() {
    for helper in ["contractclient", "contractargs"] {
        let source = format!(
            r#"#[{helper}(name="Feed")] trait Feed {{fn fee();}}
            #[contractimpl] impl Test {{pub fn ok(){{}}}}"#
        );
        assert!(error(&source).contains("duplicate client name Feed"));
    }
    for (declaration, name) in [
        (
            r#"#[contractclient(name="Rates")] trait T { fn fee(); fn try_fee(); }"#,
            "Rates::fee",
        ),
        (
            r#"#[contractclient(name="Rates")] trait T { fn new(n: u32); }"#,
            "Rates::new",
        ),
        (
            r#"#[contracttrait] trait Rate { fn fee(); fn try_fee(); }"#,
            "RateClient::fee",
        ),
        (
            "#[contractimpl] impl Test { pub fn new() {} }",
            "TestClient::new",
        ),
        (
            "#[contractimpl] impl Test { pub fn try_fee() {} pub fn fee() {} }",
            "TestClient::fee",
        ),
    ] {
        let msg = error(&format!(
            "{declaration} #[contractimpl] impl Test {{ pub fn other() {{}} }}"
        ));
        assert!(
            msg.contains(&format!("duplicate generated client method for {name}")),
            "{msg}"
        );
    }
}

#[test]
fn duplicates_include_auto_generated_methods_and_try_forms() {
    for (attrs, expected) in [
        (
            r#"#[contractclient(name="Peer")] trait Base {fn price();}
            #[contractclient(name="Peer",impl_only=true)] trait More {fn price(x:u32);}"#,
            "duplicate generated method Peer::price",
        ),
        (
            r#"#[contractargs(name="Pack")] trait Base {fn price();}
            #[contractargs(name="Pack",impl_only=true)] trait More {fn price();}"#,
            "duplicate generated method Pack::price",
        ),
        (
            r#"#[contractclient(name="Peer")] trait Base {fn price();}
            #[contractclient(name="Peer",impl_only)] trait More {fn try_price();}"#,
            "duplicate generated client method for Peer::price",
        ),
        (
            r#"#[contractclient(name="Peer")] trait Base {fn try_price();}
            #[contractclient(name="Peer",impl_only)] trait More {fn price();}"#,
            "duplicate generated client method for Peer::price",
        ),
        (
            r#"#[contractclient(name="Peer")] trait Base {fn price();}
            #[contractclient(name="Peer",impl_only)] trait More {fn new();}"#,
            "duplicate generated client method for Peer::new",
        ),
        (
            r#"#[contractclient(name="TestClient",impl_only)] trait More {fn check();}"#,
            "duplicate generated method TestClient::check",
        ),
        (
            r#"#[contractargs(name="TestArgs",impl_only)] trait More {fn check();}"#,
            "duplicate generated method TestArgs::check",
        ),
    ] {
        let msg = error(&format!(
            "{attrs} #[contractimpl] impl Test {{ pub fn check() {{}} }}"
        ));
        assert!(msg.contains(expected), "{attrs} -> {msg}");
    }
}

#[test]
fn generated_arguments_keep_references_through_named_and_destructured_tuples() {
    let body = r#"
        #[contractargs(name="Quote")]
        trait View {
            fn offer(e: &Env, a: u32, b: u32, c: u32, d: u32) -> u32;
            fn round(x:u32) -> u32;
        }
        #[contractimpl] impl Test {
            pub fn read(n:u32)->bool reads {} ensures {result} {
                let mut calls=0u32;
                let fields=Quote::offer(&7u32,&9u32,&11u32,&{calls += 1; n});
                let copy=fields;
                let (_,second,_,last)=fields;
                let (a,_,_,b)=Quote::offer(&7u32,&5u32,&3u32,&n);
                let round=Quote::round(&n);
                *last==n && *second==9 && *copy.3==n && *a==7 && *b==n && *round.0==n &&
                    *Quote::offer(&n,&1u32,&2u32,&3u32).0==n && calls==1
            }
        }
    "#;
    model(body);
    let invalid = error(&body.replace("*copy.3", "*copy.4"));
    assert!(
        invalid.contains("field") || invalid.contains("tuple"),
        "{invalid}"
    );
    let token = include_str!("../host/tests/values/wire/owned_handles.rt");
    compile_unverified(token).unwrap();
}
