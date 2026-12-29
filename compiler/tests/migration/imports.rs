use super::*;
use sha2::{Digest, Sha256};

fn wasm(c: &Case, name: &str, source: &str) -> String {
    let bytes = compile_unverified(source).unwrap().wasm;
    fs::write(c.0.join(name), &bytes).unwrap();
    format!("{:x}", Sha256::digest(&bytes))
}

#[test]
fn import_and_file_use_package_paths_and_emit_a_self_contained_contract() {
    let c = Case::new();
    let contract = r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,Env};
        #[contract] pub struct C;
        #[contractimpl] impl C {
            pub fn __constructor(e: Env, n:u32){}
            pub fn inc(n:u32)->u32 { n+1 }
        }"#;
    let hash = wasm(&c, "guest.wasm", contract);
    fs::write(c.0.join("Cargo.toml"), "[workspace]\nmembers=['app']\n").unwrap();
    let app = c.0.join("app");
    project(
        &app,
        "consumer",
        &r#"#![no_std]
        use soroban_sdk::{contractfile,contract,contractimpl,Env,Val,Vec,Address,Bytes,IntoVal};
        mod old;
        mod current { soroban_sdk::contractimport!(file="../guest.wasm",sha256="DIGEST"); }
        use current::{Client as Latest,Args};
        const CODE:&[u8]=contractfile!(sha256="DIGEST",file="../guest.wasm");
        #[contract] pub struct Consumer;
        #[contractimpl] impl Consumer {
            pub fn compare(e:Env,n:u32)->(bool,bool,Vec<Val>,Vec<Val>) {
                let a=Bytes::from_slice(&e,CODE);
                let b=Bytes::from_slice(&e,old::WASM);
                let c=Bytes::from_slice(&e,current::WASM);
                (a==b,b==c, Args::inc(&n).into_val(&e),old::Args::__constructor(&n).into_val(&e))
            }
            pub fn call(e:Env,target:Address,n:u32)->u32{ Latest::new(&e,&target).inc(&n) }
            pub fn other(e:Env,target:Address,n:u32)->u32{ old::Client::new(&e,&target).inc(&n) }
        }"#
        .replace("DIGEST", &hash),
    );
    fs::write(
        app.join("src/old.rs"),
        "soroban_sdk::contractimport!(file=\"../guest.wasm\");",
    )
    .unwrap();
    run(&c, &["--dry-run"], true);
    assert!(!c.0.join("rattle").exists());
    run(&c, &[], true);
    let rt = fs::read_to_string(c.0.join("rattle/consumer.rt")).unwrap();
    assert!(rt.contains(&hash));
    assert!(!rt.contains("../guest.wasm"));
    let before = compile_unverified(&rt).unwrap();
    fs::write(c.0.join("guest.wasm"), "changed").unwrap();
    assert_eq!(before.wasm, compile_unverified(&rt).unwrap().wasm);
}

#[test]
fn the_imported_contract_trait_has_an_env_for_each_method_but_no_env_on_the_wire() {
    let c = Case::new();
    wasm(
        &c,
        "rates.wasm",
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,contracttype,Env};
        #[contract] pub struct Rates;
        #[contracttype] pub struct Quote { pub units:u32 }
        #[contractimpl] impl Rates {
            pub fn __constructor(_e:Env, base:u32) {}
            pub fn quote(n:u32)->Quote { Quote{units:n} }
        }"#,
    );
    let consumer = r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,Env,Address,IntoVal,Vec,Val};
        mod rates { soroban_sdk::contractimport!(file="rates.wasm"); }
        #[contract] pub struct PriceDesk;
        #[contractimpl] impl rates::Contract for PriceDesk {
            fn __constructor(e:Env, base:u32) {
                e.storage().instance().set(&0u32,&base);
            }
            fn quote(e:Env, n:u32)->rates::Quote {
                let base:u32=e.storage().instance().get(&0u32).unwrap_or(0);
                rates::Quote { units:n.saturating_add(base) }
            }
        }
        #[contractimpl] impl PriceDesk {
            pub fn relay(e:Env, desk:Address, n:u32)->rates::Quote {
                rates::Client::new(&e,&desk).quote(&n)
            }
            pub fn init_args(e:Env, base:u32)->Vec<Val> {
                rates::Args::__constructor(&base).into_val(&e)
            }
        }"#;
    project(&c.0, "adapter", consumer);
    run(&c, &[], true);
    let rt = fs::read_to_string(c.0.join("rattle/adapter.rt")).unwrap();
    let guest = compile_unverified(&rt).unwrap();
    let info = rattle_soroban::inspect_sdk_wasm(&guest.wasm).unwrap();
    for (method, arity) in [
        ("__constructor", 1),
        ("quote", 1),
        ("relay", 2),
        ("init_args", 1),
    ] {
        assert_eq!(info.functions[method], arity);
    }
    let omitted = consumer.replace("fn quote(e:Env, n:u32)", "fn quote(n:u32)");
    let (text, _) = rattle_soroban::embed_contract_files(omitted, &c.0, &c.0).unwrap();
    let why = compile_unverified(&text)
        .err()
        .expect("implementation omitted Env");
    assert!(why.contains("does not match"), "{why}");
    let reserved = consumer.replace(").quote(&n)", ").__constructor(&n)");
    let (text, _) = rattle_soroban::embed_contract_files(reserved, &c.0, &c.0).unwrap();
    let why = compile_unverified(&text)
        .err()
        .expect("reserved client callback");
    assert!(why.contains("__constructor"), "{why}");
}

#[test]
fn contractimport_keeps_the_generated_client_distinct_from_a_legacy_type() {
    let c = Case::new();
    wasm(
        &c,
        "legacy.wasm",
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,contracttype};
        #[contracttype] pub struct Client { pub whole:u32 }
        #[contracttype] pub struct Client2 { pub fraction:u32 }
        #[contract] pub struct Rates;
        #[contractimpl] impl Rates {
            pub fn parts(n:u32)->(Client, Client2) {
                (Client {whole:n/10}, Client2 {fraction:n%10})
            }
        }"#,
    );
    let source = r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,Env,Address};
        mod rates { soroban_sdk::contractimport!(file="legacy.wasm"); }
        #[contract] pub struct Counter;
        #[contractimpl] impl Counter {
            pub fn split(e:Env,desk:Address,n:u32)->(rates::Client3,rates::Client2) {
                rates::Client::new(&e,&desk).parts(&n)
            }
        }"#;
    project(&c.0, "reader", source);
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/reader.rt")).unwrap();
    assert!(text.contains(r#"// SDK collision "Client" -> "Client3""#));
    let guest = compile_unverified(&text).unwrap();
    let info = rattle_soroban::inspect_sdk_wasm(&guest.wasm).unwrap();
    assert_eq!(info.functions["split"], 2);
    let reversed = source.replace(
        "(rates::Client3,rates::Client2)",
        "(rates::Client2,rates::Client3)",
    );
    let (text, _) = rattle_soroban::embed_contract_files(reversed, &c.0, &c.0).unwrap();
    assert!(compile_unverified(&text).is_err());
}

#[test]
fn only_sdk_file_macros_in_executable_code_are_embedded() {
    let c = Case::new();
    let hash = wasm(&c, "lib.wasm", COUNTER);
    let source = r#"#![no_std]
        use soroban_sdk::{contract, contractimpl, Env, Bytes};
        // contractfile!(file="absent.wasm")
        #[contract]struct Test;
        #[contractimpl]impl Test{
            pub fn code(e: Env)->Bytes{
                Bytes::from_slice(&e,soroban_sdk::contractfile!(file="./lib.wasm",sha256="SHA"))
            }
        }
        #[cfg(test)]mod excluded {soroban_sdk::contractimport!(file="absent.wasm");}"#
        .replace("SHA", &hash);
    fs::write(c.0.join("single.rs"), source).unwrap();
    run(&c, &["single.rs"], true);
    let rt = fs::read_to_string(c.0.join("rattle/single.rt")).unwrap();
    assert!(rt.contains("// contractfile!"));
    assert!(!rt.contains("lib.wasm"));
    assert!(compile_unverified(&rt).is_ok());
}

#[test]
fn named_items_other_than_declarative_rules_reach_the_parser_unchanged() {
    let c = Case::new();
    let hash = wasm(&c, "next.wasm", COUNTER);
    let prefix = "unexpected! Name { @tokens }";
    let source =
        format!(r#"{prefix} const CODE:&[u8]=contractfile!(file="next.wasm",sha256="{hash}");"#);
    let (text, files) = rattle_soroban::embed_contract_files(source, &c.0, &c.0).unwrap();
    assert!(text.starts_with(prefix));
    assert!(!text.contains("next.wasm"));
    assert_eq!(files.len(), 1);
    assert!(files.contains(&c.0.join("next.wasm").canonicalize().unwrap()));
}

#[test]
fn inactive_declarative_rules_do_not_resolve_files() {
    let c = Case::new();
    let source = r#"#![no_std]
        use soroban_sdk::{contract, contractimpl};
        macro_rules! choose {
            (old) => { soroban_sdk::contractimport!(file="absent.wasm") };
            (current) => { 7u32 };
        }
        #[contract]pub struct Test;
        #[contractimpl]impl Test{
            pub fn current()->u32 { choose!(current) }
        }"#;
    project(&c.0, "choice", source);
    run(&c, &[], true);
    let rt = fs::read_to_string(c.0.join("rattle/choice.rt")).unwrap();
    assert!(rt.contains("absent.wasm"));
    assert!(compile_unverified(&rt).is_ok());
}

#[test]
fn import_failures_leave_the_output_directory_absent() {
    let c = Case::new();
    wasm(&c, "ok.wasm", COUNTER);
    fs::write(c.0.join("wrong.wasm"), "wrong").unwrap();
    fs::write(c.0.join("empty.wasm"), b"\0asm\x01\0\0\0").unwrap();
    fs::write(c.0.join("bad.wasm"), b"\0asm\x01\0\0\0\x01").unwrap();
    symlink("ok.wasm", c.0.join("file.wasm")).unwrap();
    for (invocation, reason) in [
        (
            "contractimport!(file=\"ok.wasm\", sha256=\"bad\");",
            "sha256 does not match",
        ),
        ("contractimport!(file=\"wrong.wasm\");", "core Wasm"),
        (
            "contractimport!(file=\"empty.wasm\");",
            "no Soroban contract specification",
        ),
        ("contractimport!(file=\"bad.wasm\");", "Cannot import"),
        ("contractimport!(file=\"missing\");", "Cannot import"),
        ("contractimport!(file=\"file.wasm\");", "symlinks"),
        (
            "contractimport!(file=\"../ok.wasm\");",
            "relative and inside",
        ),
        (
            "contractimport!(file=\"/outside.wasm\");",
            "relative and inside",
        ),
        ("contractimport!(file=\"src\");", "regular Wasm file"),
        ("contractimport!(sha256=\"x\");", "Expected a file argument"),
        ("contractimport!(file=\"a\",file=\"b\");", "unique"),
        ("contractimport!(file=0);", "string literals"),
        (
            "const W:&[u8]=contractfile!(file=\"ok.wasm\");",
            "requires a sha256",
        ),
    ] {
        project(&c.0, "app", &format!("{COUNTER}\n{invocation}"));
        let err = run(&c, &[], false);
        assert!(err.contains(reason), "{invocation}: {err}");
        assert!(!c.0.join("rattle").exists());
    }
}

#[test]
fn repeated_imports_have_an_aggregate_limit() {
    let c = Case::new();
    // A valid empty module with a single large, inert custom section.
    let mut full = b"\0asm\x01\0\0\0\0\x80\x80\x38\0".to_vec();
    full.resize(12 + 7 * 131072, 0);
    fs::write(c.0.join("large.wasm"), &full).unwrap();
    let digest = format!("{:x}", Sha256::digest(&full));
    let mut source = COUNTER.to_owned();
    for n in 0..5 {
        source.push_str(&format!(
            "\nconst V{n}:&[u8]=contractfile!(file=\"large.wasm\",sha256=\"{digest}\");"
        ));
    }
    project(&c.0, "app", &source);
    let err = run(&c, &[], false);
    assert!(err.contains("4 MiB"), "{err}");
}

#[test]
fn direct_cli_build_refuses_to_replace_an_import() {
    let c = Case::new();
    let digest = wasm(&c, "rates.wasm", HELLO);
    let file = c.0.join("app.rt");
    let imported = c.0.join("rates.wasm");
    let original = fs::read(&imported).unwrap();
    fs::write(
        &file,
        format!(
            r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{{contract,contractfile,contractimpl,Bytes,Env}};
const W:&[u8]=contractfile!(file="rates.wasm",sha256="{digest}");
#[contract] pub struct C;
#[contractimpl] impl C {{pub fn code(e:Env)->Bytes{{Bytes::from_slice(&e,W)}}}}"#
        ),
    )
    .unwrap();
    let build = |dest: &str| {
        Command::new(CLI)
            .arg("build")
            .arg(&file)
            .args(["--unverified", "-o"])
            .arg(c.0.join(dest))
            .output()
            .unwrap()
    };
    let rejected = build("rates.wasm");
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("imported Wasm file"),
        "{rejected:?}"
    );
    let built = build("output.wasm");
    assert!(built.status.success(), "{built:?}");
    assert_eq!(fs::read(imported).unwrap(), original);
    // Trailing zeroes can be elided because Wasm initializes memory to
    // zero. Compare the initialized bytes, not a substring of the module.
    let output = fs::read(c.0.join("output.wasm")).unwrap();
    let mut memory = vec![0u8; original.len()];
    for part in wasmparser::Parser::new(0).parse_all(&output) {
        if let wasmparser::Payload::DataSection(section) = part.unwrap() {
            for item in section {
                let data = item.unwrap();
                let wasmparser::DataKind::Active {
                    offset_expr,
                    memory_index: 0,
                } = data.kind
                else {
                    panic!("expected memory zero")
                };
                let wasmparser::Operator::I32Const { value } =
                    offset_expr.get_operators_reader().read().unwrap()
                else {
                    panic!("expected a constant offset")
                };
                let start = value as usize;
                memory[start..start + data.data.len()].copy_from_slice(data.data);
            }
        }
    }
    assert_eq!(memory, original);
}

#[test]
fn embedding_obeys_the_selected_root_and_has_a_nesting_limit() {
    let a = Case::new();
    let b = Case::new();
    let deep = format!(
        "{}contractfile!(file=\"guest.wasm\"){}",
        "(".repeat(129),
        ")".repeat(129)
    );
    let err = rattle_soroban::embed_contract_files(deep.clone(), &a.0, &b.0).unwrap_err();
    assert!(err.to_string().contains("inside the SDK import workspace"));
    let err = rattle_soroban::embed_contract_files(deep, &a.0, &a.0).unwrap_err();
    assert!(err.to_string().contains("nesting is too deep"));
}
