use crate::{contract, error, model, rejected};

#[test]
fn inherited_sdk_constants_follow_the_trait_in_bodies_and_rules() {
    let src = r#"
        type Units=u32;
        const LOT:u32=10;
        #[contracttrait] pub trait Pricing {
            const SCALE:Units=100;
            const PAIR:u32=Self::SCALE * 2;
            fn batches(n:u32)->u32
                ensures { result == n / Self::SCALE }
            { n / Self::SCALE }
            fn minimum()->u32
                ensures { result == 20 && result == Self::PAIR }
            { assert_eq!(Self::SCALE,10u32); Self::PAIR }
        }
        #[contractimpl(contracttrait)] impl Pricing for Test {
            const SCALE:u32=LOT;
        }
        #[contractimpl] impl Test {
            const SCALE:u32=5;
            pub fn config()->u32 ensures { result == 35 } {
                Self::SCALE + <Self as Pricing>::SCALE + Test::PAIR
            }
        }"#;
    model(src);
    assert!(rejected(&src.replace("result == 35", "result == 30")).contains("ensures"));
    model(&src.replace("PAIR", "r#type"));
    for path in ["Test::Pricing::SCALE", "Self::Pricing::default::SCALE"] {
        let why = error(&src.replace("<Self as Pricing>::SCALE", path));
        assert!(why.contains("as Pricing>::SCALE"), "{why}");
    }
    let wasm = rattle_soroban::compile_unverified(&contract(src))
        .unwrap()
        .wasm;
    let api = rattle_soroban::interface(&wasm, "Quotes").unwrap().source;
    assert!(api.contains("fn batches") && api.contains("fn minimum"));
    assert!(!api.contains("SCALE") && !api.contains("PAIR"));

    // The inherited body must use the declaration's value when the
    // implementing contract supplies no override.
    model(
        &src.replace("const SCALE:u32=LOT;", "")
            .replace("result == 20", "result == 200")
            .replace("SCALE,10u32", "SCALE,100u32")
            .replace("result == 35", "result == 305"),
    );
}

#[test]
fn inherited_constant_resolution_preserves_guarded_match_patterns() {
    // A matches! guard isn't a comma-separated list of expressions. Resolve
    // the inherited constant outside the macro and retain the pattern tokens.
    let source = r#"
        #[contracttrait] pub trait Quota {
            const CAP:u32=3u32 + 4;
            fn allowed(n:u32)->bool ensures {result == (n <= 7)} {
                let limit=Self::CAP;
                matches!(Some(n), Some(value) if value <= limit)
            }
        }
        #[contractimpl(contracttrait)] impl Quota for Test {}
    "#;
    model(source);
    let stricter = source.replace("value <= limit", "value < limit");
    assert!(rejected(&stricter).contains("ensures"));
}

#[test]
fn implementing_a_client_does_not_hide_an_unresolved_trait_member() {
    // The ordinary method matches its implementation. Client validation
    // must still see the opaque member after collecting local methods.
    let source = r#"
        #[contractclient(name="RatesClient")]
        pub trait Rates { fn rate()->u32; extra_members!(); }
        #[contractimpl] impl Rates for Test { fn rate()->u32 {7} }
    "#;
    let why = error(source);
    assert!(why.contains("unique method signatures only"), "{why}");
    rattle_soroban::compile_unverified(&contract(&source.replace("extra_members!();", "")))
        .unwrap();
}

#[test]
fn trait_constants_do_not_shadow_an_inherent_method_or_another_trait() {
    let src = r#"
        #[contracttrait] pub trait First {
            const price:u32=7;
            const LIMIT:u32=20;
            fn own()->u32 ensures {result==27} {Self::price+Self::LIMIT}
        }
        #[contractimpl(contracttrait)] impl First for Test {}
        #[contracttrait] pub trait Second {
            const LIMIT:u32=2;
            fn other()->u32 ensures {result==2} {Self::LIMIT}
        }
        #[contractimpl(contracttrait)] impl Second for Test {}
        #[contractimpl] impl Test {
            fn price()->u32 {1}
            pub fn combined()->u32 ensures {result==23} {
                Self::price()+<Self as First>::LIMIT+<Test as Second>::LIMIT
            }
        }"#;
    model(src);
    let free = format!("{src} fn unbound()->u32 {{ Self::LIMIT }}");
    assert!(!error(&free).is_empty());
    for expression in ["Test::LIMIT", "Self::LIMIT"] {
        let why = error(&src.replace("<Test as Second>::LIMIT", expression));
        assert!(why.contains("ambiguous associated constant"), "{why}");
    }
    for expression in [
        "<Self as Second>::price",
        "<&Test as First>::LIMIT",
        "<Test<u32> as First>::LIMIT",
        "<Test>::Second::LIMIT",
        "Self::MISSING",
    ] {
        assert!(!error(&src.replace("<Test as Second>::LIMIT", expression)).is_empty());
    }
}

#[test]
fn sdk_constant_obligations_apply_to_unused_initializers_and_overrides() {
    let src = r#"
        #[contracttrait] pub trait Quotes {
            const REQUIRED:u32;
            const SCALE:u32=100;
            fn sample()->u32 ensures {result==7} {7}
        }
        #[contractimpl(contracttrait)] impl Quotes for Test {
            const REQUIRED:u32=10;
            const SCALE:u32=5;
        }"#;
    model(src);
    for (from, to, why) in [
        ("const REQUIRED:u32=10;", "", "requires associated constant"),
        (
            "const SCALE:u32=5;",
            "const OTHER:u32=5;",
            "unknown associated constant",
        ),
        (
            "const SCALE:u32=5;",
            "const SCALE:usize=5;",
            "type does not match",
        ),
        ("const SCALE:u32=5;", "const SCALE:u32=true;", "expected"),
        ("const SCALE:u32=100;", "const SCALE:u32=true;", "expected"),
        (
            "const SCALE:u32=100;",
            "const SCALE:u32=env::get_ledger_sequence();",
            "closed integer arithmetic",
        ),
        (
            "const SCALE:u32=100;",
            "const SCALE:u32=5; const SCALE:u32=7;",
            "unique concrete trait constant",
        ),
        (
            "const SCALE:u32=5;",
            "const SCALE:u32=5; const SCALE:u32=7;",
            "unique concrete associated constant",
        ),
        (
            "const SCALE:u32=5;",
            "const SCALE:u32=Self::SCALE;",
            "recursive constant",
        ),
        (
            "const SCALE:u32=5;",
            "const SCALE:u32=4 / 0;",
            "division by zero",
        ),
        (
            "const SCALE:u32=100;",
            "#[view] const SCALE:u32=100;",
            "unique concrete trait constant",
        ),
        (
            "const SCALE:u32=5;",
            "#[view] const SCALE:u32=5;",
            "unique concrete associated constant",
        ),
    ] {
        let message = error(&src.replace(from, to));
        assert!(message.contains(why), "{to}: {message}");
    }
}

#[test]
fn inherited_clauses_are_checked_in_the_implementing_contract() {
    let body = r#"
        #[contractimpl(contracttrait)] impl S for Test { fn cap()->u32 ensures {result==7} {7} }
        #[contracttrait] pub trait S {
            fn cap()->u32;
            fn spare(used:u32)->u32 ensures {result<=7} {Self::cap().saturating_sub(used)}
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("result<=7", "result<7")).contains("ensures"));
    let without = body.replace("ensures {result<=7}", "");
    let err = rattle_soroban::compile(&contract(&without), true)
        .err()
        .unwrap();
    assert!(
        err.contains("spare") && err.contains("specification"),
        "{err}"
    );
}

#[test]
fn a_named_client_calls_the_contract_even_when_the_trait_provides_a_default() {
    let source = r#"
        #[contractclient(name="Remote")]
        pub trait Fee { fn fee(n:u32) -> u32 { n.saturating_add(1) } }
        #[contractimpl] impl Fee for Test {}
        #[contractimpl] impl Test {
            pub fn local(x:u32) -> u32 ensures { result == x.saturating_add(1) } { Self::fee(x) }
            pub fn external(e:Env, to:Address, x:u32) -> u32
                calls { Remote::new(&e,&to).fee(&x) }
                ensures { result == response(0) }
            { Remote::new(&e,&to).fee(&x) }
        }
    "#;
    model(source);
    let wasm = rattle_soroban::compile_unverified(&contract(source))
        .unwrap()
        .wasm;
    let api = rattle_soroban::interface(&wasm, "Read").unwrap().source;
    assert!(
        api.contains("fn local") && api.contains("fn external") && !api.contains("fn fee"),
        "{api}"
    );
    let wrong = source.replace(
        "calls { Remote::new(&e,&to).fee(&x) }",
        "calls { Remote::new(&e,&to).fee(&0u32) }",
    );
    assert!(rejected(&wrong).contains("call"));
}

#[test]
fn contractspecfn_resolves_qualified_unit_struct_owners_completely() {
    let source = r#"
        mod api { pub struct Info; }
        mod quotes {
            use soroban_sdk::contractspecfn;
            #[contractspecfn(name = "super::api::Info", export = false)]
            pub trait Rate { fn discount(n:u32) -> u32 { n } }
        }
        #[contractimpl] impl Test {
            pub fn read(e:Env) -> Bytes reads {} {
                Bytes::from_slice(&e, &api::Info::spec_xdr_discount())
            }
        }
    "#;
    model(source);
    let compile = |s: &str| {
        rattle_soroban::compile_unverified(&contract(s))
            .unwrap()
            .wasm
    };
    let direct = source.replace("\"super::api::Info\"", "crate::api::Info");
    assert_eq!(compile(source), compile(&direct));
    for path in [
        "super::api",
        "super::api::Missing",
        "super::api::Info::Unknown",
    ] {
        let msg = error(&source.replace("super::api::Info", path));
        assert!(msg.contains("unknown contractspecfn type"), "{path}: {msg}");
    }
}

#[test]
fn ordinary_impl_can_reuse_private_trait_helpers() {
    model(
        r#"trait Helper { fn count(n:u32)->u32; }
        impl Helper for Test { fn count(n:u32)->u32{n.saturating_add(1)} }
        #[contractimpl] impl Test {
            pub fn f(n:u32)->u32 ensures { result>0 } {Self::count(n)}
        }"#,
    );
}

#[test]
fn a_trait_cannot_change_its_abi_or_drop_required_methods() {
    for (source, reason) in [
        ("trait A{fn f();fn f();}", "unique concrete"),
        ("trait A{fn f(&self);}", "unique concrete"),
        (
            "trait A{fn f();} impl A for Test{fn f(&self){}}",
            "does not match A::f",
        ),
        ("trait A{fn f<T>();}", "unique concrete"),
        ("trait A{} trait A{}", "duplicate trait"),
        (
            "trait A{fn f();} #[contractimpl] impl A for Test{}",
            "missing required method",
        ),
        (
            "trait A{fn f(e:&Env);} impl A for Test{fn f(e:Env){}}",
            "does not match A::f",
        ),
        (
            "trait A{fn f()->bool;} impl A for Test{fn f()->u32{0}}",
            "does not match A::f",
        ),
        ("trait A{} impl A for Test{fn g(){}}", "unknown method"),
        ("trait A{} impl A for Test{pub fn g(){}}", "without pub"),
        (
            "trait A{} impl A for Test{} impl A for Test{}",
            "one local declaration",
        ),
        (
            "#[contractimpl] impl Unknown for Test{}",
            "one local declaration",
        ),
        (
            "trait A{} #[contractimpl(contracttrait)] impl A for Test{}",
            "require #[contracttrait]",
        ),
        (
            "#[contractimpl(contracttrait)] impl Test{}",
            "requires impl Trait",
        ),
        ("#[contractimpl(other)] impl Test{}", "unsupported Soroban"),
        (
            "#[contracttrait] trait A{#[cfg(test)] fn f() {}}",
            "unsupported Soroban",
        ),
    ] {
        let e = error(source);
        assert!(e.contains(reason), "{source}: {e}");
    }
}

#[test]
fn implementing_a_client_does_not_make_nonmethod_items_or_unknown_sdk_items_valid() {
    for (input, reason) in [
        (
            r#"#[contractclient(name="AClient")] pub trait A {const ID:u32;fn f();}
            #[contractimpl] impl A for Test {fn f(){}}"#,
            "method",
        ),
        (
            r#"#[contractimpl] impl Test {pub fn f(){soroban_token_sdk::Unknown::bad();}}"#,
            "Unknown",
        ),
    ] {
        let err = error(input);
        assert!(err.contains(reason), "{err}");
    }
}

#[test]
fn trait_helpers_are_independent_of_any_local_implementation() {
    let sample = r#"
        mod remote {
            use soroban_sdk as sdk;
            use sdk::contracttrait as interface;
            #[interface(client_name="Api", args_name="Args", spec_name="Docs",
                         spec_export="false", crate_path=sdk)]
            pub trait Notice {
                fn allow(e: Env, n: u32) -> bool;
            }
        }
        use remote::{Api, Args, Docs};
        #[contractimpl]
        impl Test {
            pub fn call(e: Env, to: Address, n: u32) -> bool
                reads {}
                calls { Api::new(&e, &to).allow(&n) }
            { Api::new(&e, &to).allow(&n) }

            pub fn args(e: Env, n: u32) -> Vec<Val>
                reads {}
            { Args::allow(&n).into_val(&e) }

            pub fn schema(e: Env) -> Bytes
                reads {}
            { Bytes::from_slice(&e, &Docs::spec_xdr_allow()) }
        }
    "#;
    model(sample);
    for default in ["NoticeClient", "NoticeArgs", "NoticeSpec"] {
        let incorrect = sample.replace(
            "use remote::{Api, Args, Docs};",
            &format!("use remote::{{Api, Args, Docs, {default}}};"),
        );
        assert!(error(&incorrect).contains(default));
    }
}

#[test]
fn callbacks_have_argument_builders_and_spec_functions_but_no_client_method() {
    let sample = r#"
        /// Setup schema helpers for deployment tools.
        pub struct Info;
        #[contractargs(name="Deploy")]
        #[contractclient(name="Other")]
        #[contractspecfn(name=Info, crate_path=soroban_sdk, export="false")]
        trait Offer { fn __constructor(e:Env,n:u32); }
        #[contractimpl]
        impl Test {
            pub fn schema(e: Env) -> Bytes reads {} {
                Bytes::from_slice(&e,&Info::spec_xdr___constructor())
            }
            pub fn args(e:Env,n:u32) -> Vec<Val> reads {} {
                Deploy::__constructor(&n).into_val(&e)
            }
            pub fn owner(e:Env,to:Address) -> Address
                reads {} ensures {result == to}
            { Other::new(&e,&to).address }
        }
    "#;
    model(sample);
    let plain = sample.replace("/// Setup schema helpers for deployment tools.", "");
    let wasm = |body| {
        rattle_soroban::compile_unverified(&contract(body))
            .unwrap()
            .wasm
    };
    assert_eq!(wasm(sample), wasm(&plain));
    let call = r#"#[contractimpl] impl Test {
        pub fn bad(e:Env,to:Address) { Other::new(&e,&to).__constructor(&7u32); }
    }"#;
    let err = error(&format!("{sample}{call}"));
    assert!(err.contains("__constructor"), "{err}");
    assert!(error(&sample.replace("__constructor", "__hidden")).contains("reserved contract entry"));
}

#[test]
fn empty_attribute_lists_generate_the_default_interface_and_helpers() {
    use rattle_soroban::{compile, verifier::verify};
    let mut source = contract(
        r#"
        #[contracttype] pub struct Quote { pub price: u32 }
        #[contracttrait] pub trait Rates { fn buy(e:Env, offer:Quote); }
        #[contractimpl] impl Test {
            pub fn schema(e:Env) -> Bytes reads {} {
                Bytes::from_slice(&e, &RatesSpec::spec_xdr_buy())
            }
            pub fn args(e:Env, q:Quote) -> Vec<Val> reads {} {
                RatesArgs::buy(&q).into_val(&e)
            }
        }
        "#,
    );
    source.insert_str(0, "#![crate_name = \"rates\"]\n");
    let mut expanded = source.clone();
    for attr in ["contract", "contracttype", "contracttrait", "contractimpl"] {
        expanded = expanded.replace(&format!("#[{attr}]"), &format!("#[{attr}()]"));
    }
    let default = compile(&source, true).unwrap();
    let explicit = compile(&expanded, true).unwrap();
    assert_eq!(explicit.wasm, default.wasm);
    verify(&explicit.wasm, &explicit.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn trait_macros_check_names_owners_exports_and_sdk_aliases() {
    for (decl, why) in [
        (
            r#"#[contracttrait(client_name="Two words")] trait I{}"#,
            "token",
        ),
        (
            r#"#[contracttrait(args_name="Call", client_name="Call")] trait I{}"#,
            "duplicate generated trait type",
        ),
        (
            r#"#[contracttrait(spec_name="One",spec_name="Two")] trait I{}"#,
            "repeated",
        ),
        (
            r#"#[contracttrait(crate_path="wrong")] trait I{}"#,
            "crate_path",
        ),
        (
            r#"#[contracttrait(spec_export)] trait I{fn f();}"#,
            "spec_export",
        ),
        (
            r#"#[contractspecfn] trait I{}"#,
            "give #[contractspecfn] a name",
        ),
        (
            r#"#[contractspecfn(name="Unknown",export=false)] trait I{}"#,
            "unknown contractspecfn type",
        ),
        (
            r#"struct Info; #[contractspecfn(name="Info",export=false,bogus)] trait I{}"#,
            "repeated",
        ),
        (
            r#"struct Info; #[contractspecfn(name="Info")] trait I{fn foo();}"#,
            "export = false",
        ),
        (
            r#"struct Info; #[contractspecfn(name="Info",export=false,crate_path="other")] trait I{}"#,
            "crate_path",
        ),
        (
            r#"type Info = u32; #[contractspecfn(name="Info",export=false)] trait I{}"#,
            "unknown contractspecfn type",
        ),
    ] {
        let msg = error(&format!(
            "{decl} #[contractimpl] impl Test {{pub fn ok(){{}}}}"
        ));
        assert!(msg.contains(why), "{decl} -> {msg}");
    }
}

#[test]
fn resolved_declaration_paths_do_not_change_the_wire_contract() {
    use rattle_soroban::{compile, verifier::verify};
    let canonical = include_str!("../parity/journal/contract.rt");
    let expected = compile(canonical, true).unwrap();
    verify(&expected.wasm, &expected.checks.unwrap().contracts, None).unwrap();
    for spelling in [
        r#"crate_path="soroban_sdk""#,
        "crate_path = sdk",
        "crate_path = soroban_sdk",
        "crate_path = ::soroban_sdk",
    ] {
        let other = canonical.replace(r#"crate_path = "sdk""#, spelling);
        assert_ne!(canonical, other);
        assert_eq!(expected.wasm, compile(&other, true).unwrap().wasm);
    }
    // Exercise a module-local alias resolved via a re-export, plus
    // event options on either side of the SDK path.
    let body = r#"
        pub mod view { pub use soroban_sdk as onchain; }
        use view::onchain as s;
        #[s::contractevent(sparse, crate_path = "s", topics = ["quota"])]
        pub struct Quota { pub n: u32 }
        #[s::contracttrait(crate_path = "s")]
        pub trait Rates {
            fn daily() -> u32 ensures { result == 4 } { 4 }
        }
        #[s::contractimpl(contracttrait = "true", crate_path = "s")]
        impl Rates for Test {}
        #[s::contractimpl(crate_path = s)]
        impl Test {
            pub fn show() -> u32 ensures { result == 4 } { Self::daily() }
        }
    "#;
    assert!(model(body).contains("daily"));
    let off = body.replace("contracttrait = \"true\"", "contracttrait = false");
    let off = off.replace("u32 ensures { result == 4 } { 4 }", "u32 { 4 }");
    let exports = |body| {
        rattle_soroban::analyze_source(&contract(body))
            .unwrap()
            .exports
    };
    assert!(exports(body).contains("daily"));
    assert!(!exports(&off).contains("daily"));
    assert!(model(&off).contains("show"));
}

#[test]
fn a_crate_path_cannot_treat_an_arbitrary_module_as_the_sdk() {
    let journal = include_str!("../parity/journal/contract.rt");
    for tag in [
        "sdk::contract",
        "sdk::contractimpl",
        "contracttype",
        "contractevent",
        "sdk::contracterror",
    ] {
        let old = format!(r#"#[{tag}(crate_path = "sdk""#);
        for (value, msg) in [
            (r#""sdk::token""#, "crate_path must resolve"),
            (r#""Journal""#, "crate_path must resolve"),
            (r#"sdk, crate_path="sdk""#, "repeated"),
            ("false", "expected"),
            (r#""sdk::<u32>""#, "expected"),
        ] {
            let src = journal.replace(&old, &format!("#[{tag}(crate_path = {value}"));
            assert_ne!(src, journal);
            let err = rattle_soroban::compile_unverified(&src).err().unwrap();
            assert!(err.contains(msg), "{tag} {value}: {err}");
        }
    }
    for option in ["contracttrait,contracttrait=false", "export", "other=1"] {
        let err = error(&format!(
            "#[contractimpl({option})] impl Test {{pub fn run(){{}}}}"
        ));
        assert!(err.contains("unsupported Soroban"), "{err}");
    }
}

#[test]
fn sdk_trait_signatures_compare_concrete_aliases_without_erasing_references() {
    let api = r#"
        #[contracttrait] pub trait Quotas {
             fn price(e: &Env, n: &Units) -> Option<Charge>;
        }
        type Units = Charge;
        type Charge = u32;
        #[contractimpl(contracttrait)] impl Quotas for Test {
             fn price(e: &Env, n: &u32) -> Option<u32> ensures {result==Some(*n)} { Some(*n) }
        }
    "#;
    model(api);
    for ty in ["u32", "&i32", "&usize"] {
        assert!(error(&api.replace("n: &u32", &format!("n: {ty}"))).contains("does not match"));
    }
    assert!(
        error(&api.replace("type Charge = u32;", "type Charge = Units;")).contains("recursive")
    );
}

#[test]
fn exported_trait_associated_types_determine_arguments_results_and_client_unpacking() {
    let api = r#"
        #[contracterror] pub enum Declined { Limit=1 }
        trait Quota { type Units; type Reply; fn buy(n:Self::Units)->Self::Reply; }
        #[contractimpl] impl Quota for Test {
            fn buy(n:Self::Units)->Self::Reply {
                let units: Self::Units=n;
                if units>3 {Err(Declined::Limit)} else {Ok(units)}
            }
            type Units=u32;
            type Reply=Result<u32,Declined>;
        }
        #[contractimpl] impl Test {
            pub fn relay(e:Env,to:Address,n:u32)->u32 { TestClient::new(&e,&to).buy(&n) }
        }
    "#;
    let bytes = rattle_soroban::compile_unverified(&contract(api))
        .unwrap()
        .wasm;
    let spec = rattle_soroban::interface(&bytes, "Orders").unwrap().source;
    assert!(spec.contains("fn buy(n: u32)"), "{spec}");
    assert!(!spec.contains("Self::"));
    for (from, to, why) in [
        ("type Units=u32;", "", "missing associated type"),
        (
            "type Units=u32;",
            "type Fee=u32;type Units=u32;",
            "unknown associated type",
        ),
        (
            "fn buy(n:Self::Units)->Self::Reply {",
            "fn buy(n:i32)->Self::Reply {",
            "does not match",
        ),
    ] {
        let msg = error(&api.replace(from, to));
        assert!(msg.contains(why), "{msg}");
    }
}

#[test]
fn impl_helpers_do_not_publish_their_methods_or_expose_private_siblings() {
    let api = r#"
        use remote::{Client, Inputs, Schedule, Schema};
        mod remote {
            use soroban_sdk::{contractclient as remote, contractargs, contractspecfn, Env};
            pub struct Schedule;
            pub struct Schema;
            #[remote(name="Client",crate_path="soroban_sdk")]
            #[contractargs(name="Inputs")]
            #[contractspecfn(name="Schema",export="false")]
            impl Schedule {
                fn fee(n:u32)->u32 { n.saturating_sub(1) }
                /// Apply the current fee.
                pub fn apply(e:&Env, amount:u32)->u32 { Self::fee(amount) }
            }
        }
        #[contractimpl] impl Test {
            pub fn calculate(e:Env, n:u32)->u32 ensures {result==n.saturating_sub(1)} {
                Schedule::apply(&e,n)
            }
            pub fn forward(e:Env,to:Address,n:u32)->u32 calls { Client::new(&e,&to).apply(&n) } {
                Client::new(&e,&to).apply(&n)
            }
            pub fn args(e:Env, n:u32)->Vec<Val> reads {} { Inputs::apply(&n).into_val(&e) }
            pub fn schema(e:Env)->Bytes reads {} { Bytes::from_slice(&e,&Schema::spec_xdr_apply()) }
        }
    "#;
    model(api);
    let bytes = rattle_soroban::compile_unverified(&contract(api))
        .unwrap()
        .wasm;
    let spec = rattle_soroban::interface(&bytes, "Ledger").unwrap().source;
    assert!(spec.contains("fn calculate("), "{spec}");
    assert!(
        !spec.contains("fn apply(") && !spec.contains("fn fee("),
        "{spec}"
    );
    for (from, to) in [
        (".apply(&n)", ".fee(&n)"),
        ("Inputs::apply", "Inputs::fee"),
        ("spec_xdr_apply", "spec_xdr_fee"),
    ] {
        assert!(!error(&api.replace(from, to)).is_empty());
    }
}

#[test]
fn impl_helpers_share_owners_and_keep_the_original_contract_declaration() {
    let source = r#"
        #[contractclient(name="Preview")] #[contractargs(name="Requests")]
        impl Test {
            pub fn read(n:u32)->u32 { n }
        }
        #[contractclient(name="Preview",impl_only)]
        #[contractargs(name="Requests",impl_only=true)]
        #[contractimpl] impl Test {
            pub fn apply(n:u32)->u32 ensures {result==n} { Self::read(n) }
        }
        #[contractimpl] impl Test {
            pub fn args(e:Env,n:u32)->Vec<Val> reads {} { Requests::apply(&n).into_val(&e) }
            pub fn relay(e:Env,to:Address,n:u32)->u32 calls { Preview::new(&e,&to).read(&n) } {
                Preview::new(&e,&to).read(&n)
            }
        }
    "#;
    model(source);
    let wasm = rattle_soroban::compile_unverified(&contract(source))
        .unwrap()
        .wasm;
    let spec = rattle_soroban::interface(&wasm, "View").unwrap().source;
    assert!(
        spec.contains("fn apply(") && !spec.contains("fn read("),
        "{spec}"
    );
    for (source, reason) in [
        (
            "#[contractclient] impl Test { pub fn read(){} }",
            "give #[contractclient] a name",
        ),
        (
            "#[contractargs] impl Test { pub fn read(){} }",
            "give #[contractargs] a name",
        ),
        (
            r#"#[contractclient(name="X")] impl<T> Foo<T> { pub fn read(){} }"#,
            "require a concrete impl",
        ),
        (
            r#"#[contractclient(name="X", crate_path="other")] impl Test {}"#,
            "crate_path must resolve",
        ),
        (
            r#"#[contractclient(name="Test")] impl Test {}"#,
            "duplicate client name",
        ),
        (
            r#"#[contractclient(name="TestClient")] impl Test {}"#,
            "duplicate generated contract type",
        ),
        (
            r#"#[contractargs(name="Calls",impl_only=true)] impl Test {}"#,
            "unknown impl_only target",
        ),
        (
            r#"#[contractspecfn(name="Missing",export=false)] impl Test {}"#,
            "unknown contractspecfn type",
        ),
    ] {
        let msg = error(source);
        assert!(msg.contains(reason), "{source}: {msg}");
    }
}

#[test]
fn rust_member_macros_are_rejected_before_the_sdk_can_miss_exports() {
    let member = r#"
        macro_rules! member { () => { pub fn fee() -> u32 { 7 } } }
        #[contractimpl] impl Test { member!(); }
    "#;
    for src in [
        member.to_owned(),
        member.replace(
            "#[contractimpl]",
            "use soroban_sdk::contractimpl as expose; #[expose]",
        ),
    ] {
        assert!(error(&src).contains("macro invocations are not supported in #[contractimpl]"));
    }
    let trait_method = r#"
        mod remote {
            use soroban_sdk::contracttrait as declare;
            macro_rules! fee { () => { fn read()->u32; } }
            #[declare] pub trait Rate { fee!(); }
        }
    "#;
    assert!(error(trait_method).contains("macro invocations are not supported in #[contracttrait]"));
    let dialect = contract(member).replace("#![no_std]", "#![dialect(Rust)]\n#![soroban]");
    rattle_soroban::compile_unverified(&dialect).unwrap();
    let valid = r#"
        macro_rules! fee { () => { 7u32 } }
        macro_rules! rate { () => { fn rate()->u32 { fee!() } } }
        impl Test { rate!(); }
        trait Reading { fn base()->u32; }
        impl Reading for Test { fn base()->u32 { fee!() } }
        macro_rules! api { () => { #[contractimpl] impl Test { pub fn read()->u32 { Self::rate() } } } }
        api!();
    "#;
    rattle_soroban::compile_unverified(&contract(valid)).unwrap();
}

#[test]
fn private_aliases_preserve_references_and_public_sdk_projections_flatten_transitively() {
    model(
        r#"
        type Amount=u32;
        type Order=Amount;
        trait Local { fn amount(n:&Order)->Amount; }
        impl Local for Test { fn amount(n:&u32)->Order { *n } }
        #[contractimpl] impl Test {
            pub fn invoice(order:Order)->Amount ensures {result==order} {Self::amount(&order)}
        }
    "#,
    );
    let source = r#"
        #[contracterror] pub enum Limit { Over = 1 }
        pub type Credit=u32;
        pub type Funding=Credit;
        pub trait Fees {
            type Input;
            type Item;
            type Reply;
            fn quote(n:&Self::Input)->Self::Reply;
        }
        #[contractclient(name="Oracle")]
        #[contractimpl] impl Fees for Test {
            type Reply=Result<Self::Item,Limit>;
            type Item=Option<Self::Input>;
            type Input=Funding;
            fn quote(n:&Credit)->Self::Reply { Ok(Some(*n)) }
        }
        #[contractimpl] impl Test {
            pub fn proxy(e:Env,to:Address,n:u32)->Option<Credit> {Oracle::new(&e,&to).quote(&n)}
        }
    "#;
    let compile = |s: &str| {
        rattle_soroban::compile_unverified(&contract(s))
            .unwrap()
            .wasm
    };
    let bytes = compile(source);
    let direct = source
        .replace("type Item=Option<Self::Input>;", "type Item=Option<u32>;")
        .replace(
            "type Reply=Result<Self::Item,Limit>;",
            "type Reply=Result<Option<u32>,Limit>;",
        );
    assert_eq!(bytes, compile(&direct));
    let spec = rattle_soroban::interface(&bytes, "Books").unwrap().source;
    assert!(
        spec.contains("fn quote(n: u32)") && spec.contains("Option<u32>"),
        "{spec}"
    );
    for (from, to, reason) in [
        ("Option<Self::Input>", "Option<Self::Reply>", "recursive"),
        (
            "n:&Credit",
            "n:&<Self as Fees>::Input",
            "qualified type paths",
        ),
        (
            "Credit)->Self::Reply",
            "Credit)-><Self as Fees>::Reply",
            "qualified type paths",
        ),
        (
            "type Funding=Credit;",
            "type Funding=Option<Funding>;",
            "recursive",
        ),
        ("n:&Credit", "n:Credit", "does not match"),
    ] {
        let msg = error(&source.replace(from, to));
        assert!(msg.contains(reason), "{to}: {msg}");
    }
}

#[test]
fn argument_markers_and_private_unwrap_traits_share_a_rust_guest() {
    let source = include_str!("../host/tests/values/wire/argument_markers.rt");
    let result = rattle_soroban::compile_unverified(source).unwrap();
    let info = rattle_soroban::inspect_sdk_wasm(&result.wasm).unwrap();
    assert_eq!(info.functions.len(), 8);
    assert_eq!(info.specification.len(), 8);
    for (old, new, reason) in [
        ("impl Topics for Pair {}", "", "publish expects"),
        (
            "impl ConstructorArgs for Pair {}",
            "",
            "expected ConstructorArgs",
        ),
        (
            "impl ConstructorArgs for Delayed {}",
            "",
            "expected ConstructorArgs",
        ),
        (
            "impl TryFromVal<Env, Val> for Watch",
            "impl TryFromVal<Env, Val> for Ready",
            "needs IntoVal and TryFromVal",
        ),
        (
            "deploy_v2::<(Watch, u32)>",
            "deploy_v2::<(Watch, bool)>",
            "Bool",
        ),
        (
            "fn expect_optimized(self, msg: &'static str)",
            "fn expect_optimized(self, msg: &str)",
            "does not match",
        ),
        (
            "record.expect_optimized(\"ride\")",
            "record.expect_optimized(n)",
            "static message",
        ),
        (
            "impl IntoVal<Env, Vec<Val>> for Pair",
            "impl IntoVal<Env, Vec<Val>> for Ready",
            "needs IntoVal",
        ),
    ] {
        let err = rattle_soroban::compile_unverified(&source.replace(old, new))
            .err()
            .unwrap();
        assert!(err.contains(reason), "{old} => {new}: {err}");
    }
}

#[test]
fn sdk_names_do_not_replace_declared_traits() {
    model(
        r#"
        trait Gen { fn gen(&self) -> u32; }
        struct Item(u32);
        impl Gen for Item { fn gen(&self) -> u32 { self.0 } }
        #[contractimpl] impl Test {
            pub fn read(n:u32)->u32 reads {} ensures {result==n} {
                let item=Item(n);
                Gen::gen(&item)
            }
        }
    "#,
    );
}

#[test]
fn a_private_topic_field_sees_all_arguments_before_its_conversion() {
    let source = r#"
        struct Key(u32);
        impl IntoVal<Env,Val> for Key {
            fn into_val(&self,e:&Env)->Val {
                let count:u32=e.storage().instance().get(&0u32).unwrap();
                (self.0+count).into_val(e)
            }
        }
        #[contractimpl] impl Test {
            pub fn post(e:Env,n:u32) {
                e.events().publish((Key(n),),{e.storage().instance().set(&0u32,&2u32);n});
            }
        }
    "#;
    rattle_soroban::compile_unverified(&contract(source)).unwrap();
}

#[test]
fn a_later_tuple_field_finishes_before_the_first_private_topic_is_encoded() {
    let source = r#"
        struct Key(u32);
        impl IntoVal<Env,Val> for Key {
            fn into_val(&self,e:&Env)->Val {
                let count:u32=e.storage().instance().get(&1u32).unwrap();
                (self.0+count).into_val(e)
            }
        }
        #[contractimpl] impl Test {
            pub fn post(e:Env,n:u32)
                reads {instance[1u32]}
                modifies {instance[1u32]}
                emits { e.events().publish((8u32,n),n) }
                ensures { instance[1u32]==Some(7u32) }
            {
                let s=e.storage().instance();
                s.set(&1u32,&0u32);
                e.events().publish((Key(1),{s.set(&1u32,&7u32);n}),n);
            }
        }
    "#;
    model(source);
    let failure = rejected(&source.replace("8u32,n", "1u32,n"));
    assert!(failure.contains("emits"), "{failure}");
}

#[test]
fn lint_levels_do_not_become_sdk_options_or_change_exported_documentation() {
    let src = contract(
        r#"
        pub struct Info;
        #[contractargs(name="Deploy")]
        #[contractclient(name="Other")]
        #[contractspecfn(name=Info, export=false)]
        trait Offer {
            /// Stored in the spec for off-chain deployment tooling.
            fn __constructor(e: Env, n: u32);
        }
        #[contracttrait] pub trait Rates {
            fn rate() -> u32 { 7 }
        }
        #[contractimpl(contracttrait)] impl Rates for Test {}
        #[contractimpl] impl Test {
            pub fn schema(e:Env) -> Bytes {
                Bytes::from_slice(&e, &Info::spec_xdr___constructor())
            }
            pub fn args(e:Env,n:u32) -> Vec<Val> {
                Deploy::__constructor(&n).into_val(&e)
            }
        }
    "#,
    );
    let compile = |text: &str| rattle_soroban::compile_unverified(text).unwrap().wasm;
    let with_lints = src
        .replace(
            "#![no_std]",
            "#![forbid(unsafe_code)]\n#![no_std]\n#![deny(unused_must_use)]",
        )
        .replace(
            "use soroban_sdk",
            "#[allow(unused_imports)] use soroban_sdk",
        )
        .replace("pub struct Info", "#[allow(dead_code)] pub struct Info")
        .replace("#[contractargs", "#[allow(dead_code)] #[contractargs")
        .replace("#[contractclient", "#[warn(missing_docs)] #[contractclient")
        .replace(
            "trait Offer",
            "#[allow(clippy::too_many_arguments)] trait Offer",
        )
        .replace("fn __constructor", "#[allow(unused)] fn __constructor")
        .replace("pub trait Rates", "#[expect(dead_code)] pub trait Rates")
        .replace("impl Rates", "#[allow(unused)] impl Rates");
    let original = compile(&src);
    assert_eq!(original, compile(&with_lints));
    assert_ne!(
        original,
        compile(&with_lints.replace("off-chain", "external"))
    );
    for attr in [
        "#[allow]",
        "#[allow = true]",
        "#[cfg(feature=\"other\")]",
        "#[custom_lint(unused)]",
    ] {
        let bad = with_lints.replace("#[warn(missing_docs)]", attr);
        assert!(rattle_soroban::compile_unverified(&bad).is_err(), "{attr}");
    }
}
