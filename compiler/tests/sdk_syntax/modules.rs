use crate::{error, model};

#[test]
fn helper_names_and_constants_have_module_scope() {
    model(
        r#"
        pub mod left {
            pub const N:u32=7;
            pub fn add(n:u32)->u32{self::N + n}
        }
        mod right {
            use super::left::add as previous;
            const N:u32=9;
            pub(crate) fn add(n:u32)->u32{previous(n) + N}
        }
        use crate::right::{self as price, add as both};
        #[contractimpl] impl Test {
            pub fn result_of()->u32 ensures {result==40} {
                left::add(0)+both(0)+price::add(1)
            }
        }
    "#,
    );
}

#[test]
fn imports_and_qualified_paths_retain_sdk_abi_and_macro_arguments() {
    model(
        r#"
        use soroban_sdk as sdk;
        mod prices {
            use soroban_sdk::{contracttype as data, Env as Host, Vec as Series};
            #[data] pub struct Price {pub units:u32}
            pub const RATE:u32=5;
            pub fn list(e:&Host)->Series<u32>{
                soroban_sdk::vec![e, super::prices::RATE, Price{units:1}.units]
            }
        }
        use crate::prices::{self as p, Price as Payment};
        #[sdk::contractimpl] impl crate::Test {
            pub fn units(h:sdk::Env, a:Payment)->sdk::Vec<u32> ensures {result.len()==3} {
                let mut v=p::list(&h);
                v.push_back(a.units);
                v
            }
        }"#,
    );
}

#[test]
fn sdk_globs_resolve_nested_and_reexported_items_without_merging_owners() {
    let example = r#"
        use soroban_sdk::{events::*, xdr::*, xdr::r#const::*, xdr::int128_helpers::*};
        #[contractevent] pub struct Quote { pub value:u32 }
        #[contractimpl] impl Test {
            pub fn size() -> u32 ensures { result == 20 } { MAX_SIGNERS }
            pub fn low(n:u128) -> u64 reads {} { u128_lo(n) }
            pub fn topics(e:Env,n:u32) -> Vec<Val> reads{} { Event::topics(&Quote {value:n},&e) }
        }
    "#;
    model(example);
    model(&example.replace(
        "use soroban_sdk::{events::*, xdr::*, xdr::r#const::*, xdr::int128_helpers::*};",
        "use events::*; use xdr::*; use xdr::r#const::*; use xdr::int128_helpers::*;
         use token::*; use auth::*; use prng::*; use iter::*; use unwrap::*;",
    ));
    model("mod auth { pub const K:u32=7; } use auth::*; #[contractimpl] impl Test { pub fn read()->u32 ensures{result==7} { K } }");
    let bad =
        "use soroban_sdk::xdr::*; #[contractimpl] impl Test {pub fn echo(t:Duration)->Duration{t}}";
    assert!(error(bad).contains("ambiguous glob import"));
    model("use soroban_sdk::xdr::*; use soroban_sdk::Duration; #[contractimpl] impl Test {pub fn echo(t:Duration)->Duration reads{} {t}}");
    for source in [
        "use soroban_sdk::u32;",
        "use soroban_sdk::Bn254G1Affine;",
        "use soroban_sdk::xdr::int128_helpers::private::*;",
    ] {
        assert!(error(source).contains("supported SDK"), "{source}");
    }
}

#[test]
fn module_globs_and_reexports_preserve_relative_paths() {
    model(
        r#"
        mod amounts {
            pub mod rules { pub const LIMIT:u32=7; }
            pub use self::rules::LIMIT as MAX;
            pub fn cap(n:u32)->u32 { n.min(MAX) }
        }
        mod contract_code {
            use super::*;
            use crate::amounts::*;
            #[contractimpl] impl Test {
                pub fn limited(n:u32)->u32 ensures { result <= MAX } {cap(n)}
            }
        }"#,
    );
}

#[test]
fn qualified_xdr_types_are_lowered_in_macro_arguments() {
    model(
        r#"
        #[contractimpl]impl Test{
            pub fn ok()->bool ensures { result } {
                assert!(soroban_sdk::Val::can_represent_scval(&soroban_sdk::xdr::ScVal::U32(3)));
                soroban_sdk::Val::can_represent_scval_type(soroban_sdk::xdr::ScValType::Bool)
            }
        }
    "#,
    );
}

#[test]
fn local_and_qualified_error_names_remain_distinct() {
    model(
        r#"
        use soroban_sdk::Error as HostError;
        #[contracterror] pub enum Error { No=3 }
        #[contractimpl] impl Test {
            pub fn run()->Result<u32,HostError> reads {} {Ok(5)}
        }
    "#,
    );
}

#[test]
fn invalid_modules_are_diagnostics_without_reading_the_filesystem() {
    for (src,reason) in [
        ("use soroban_sdk::missing::Item;", "supported SDK"),
        ("use soroban_sdk::missing::api::Item;", "supported SDK"),
        ("extern crate std;", "expected a function"),
        ("mod missing;", "inline modules"),
        ("macro_rules! member {()=>{fn fee()->u32{1}}} mod missing;", "inline modules"),
        ("use missing::*; use soroban_sdk::Address;", "supported SDK"),
        ("use crate::bad as alias; use nowhere::X as bad;", "supported SDK"),
        ("mod a{} #[contractimpl] impl Test{pub fn run(){a();}}", "unknown"),
        ("#[contractimpl] impl Test{pub fn run(){soroban_sdk();}}","unknown"),
        ("#[contractimpl] impl Test{pub fn run(){soroban_sdk::Unknown();}}","unknown"),
        ("#[contractimpl] impl Test{pub fn run(){const SIZE:u32=1;}}","nested declarations"),
        ("mod a{} mod a{}","duplicate module"),
        ("mod a{#![no_std]}","module attribute"),
        ("#[inline] mod a{}","module without attributes"),
        ("use super::x;","super outside"),
        ("use crate::absent;","supported SDK or local"),
        ("mod a {pub fn get(){}} use a::missing;","supported SDK or local"),
        ("mod a{pub fn get(){}} use a::get::*;","supported SDK or local"),
        ("mod a{} use crate::a as Test;","duplicate local"),
        ("mod a{} use a::Bad; use a::Bad;","duplicate import"),
        ("use a as b; use b as a;","cyclic"),
        ("use soroban_sdk::Absent as Env;","supported SDK"),
        ("#[contractimpl] impl not_here::X {}", "expected a local contract"),
        ("mod one{pub const C:u32=1;} mod two{pub const C:u32=2;} use one::*; use two::*; #[contractimpl] impl Test{pub fn test()->u32{C}}","ambiguous glob import"),
    ] {
        let e=error(src);
        assert!(e.contains(reason),"{src}: {e}");
    }
}

#[test]
fn value_aliases_can_be_shadowed_in_their_lexical_scope() {
    model(
        r#"
        mod helper { pub fn take(n:u32)->u32{n} }
        use helper::take as value;
        #[contractimpl] impl Test {
            pub fn run(value:u32)->u32 ensures {result==value}{value}
            pub fn inner(n:u32)->u32 ensures {result==n}{
                let start=value(n);
                let next = if let Some(value)=Some(start) {value} else {value(n)};
                let x = Some(next).map(|value|value).unwrap();
                for value in 0..1 {let _=value;}
                let value=value(x);
                value
            }
        }
    "#,
    );
}

#[test]
fn sdk_exports_require_the_final_environment_identifier_used_by_the_sdk_macros() {
    let err =
        error("use soroban_sdk::Env as Host; #[contractimpl] impl Test {pub fn run(e:Host){}}");
    assert!(err.contains("keep the name Env"), "{err}");
    let err = error("mod helper{pub fn r#type()->u32{0}}");
    assert!(err.contains("non-raw item"), "{err}");
}

#[test]
fn macro_hygiene_resolves_repeated_vector_locals_and_preserves_foreign_tokens() {
    let source = r#"
        extern crate alloc;
        macro_rules! second { ($v:expr, $count:literal) => {{
            let fee = $v;
            let values = alloc::vec![fee; $count];
            values[1]
        }} }
        #[contractimpl] impl Test {
            pub fn read(n:u32) -> u32 reads {} ensures { result == n } {
                let fee = 0u32;
                second!(n, 2) + fee
            }
        }
    "#;
    model(source);
    assert!(crate::rejected(&source.replace("result == n", "result != n")).contains("ensures"));
    // Unknown macro grammars are opaque to hygiene. Their own parser
    // should see the unsupported tokens and reject them without a panic.
    let foreign = source.replace(
        "alloc::vec![fee; $count]",
        "foreign::opaque!(fee => $count)",
    );
    let msg = error(&foreign);
    assert!(msg.contains("unknown macro"), "{msg}");
}

#[test]
fn overlapping_glob_lookups_do_not_expand_exponentially() {
    let mut graph = String::from("mod root {pub fn n()->u32{1}}");
    let mut prev = String::from("root");
    for k in 1..=14 {
        graph.push_str(&format!(
            "mod m{k}{{use super::{prev}::*;use super::{prev}::*;}}"
        ));
        prev = format!("m{k}");
    }
    graph.push_str(&format!(
        "#[contractimpl] impl Test{{pub fn f()->u32{{{prev}::n()}}}}"
    ));
    let e = crate::error(&graph);
    assert!(e.contains("excessively complex glob"), "{e}");
}
