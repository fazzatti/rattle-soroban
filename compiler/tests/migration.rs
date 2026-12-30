//! Contract migration must work on untrusted source trees without invoking
//! Cargo, changing the input, clobbering files, or guessing an unsupported API.
#[path = "support/sdk_input.rs"]
mod sdk_input;
use sdk_input::plain;
#[path = "support/directory.rs"]
mod case;
#[path = "migration/sdk_rules.rs"]
mod sdk_rules;
#[path = "migration/values.rs"]
mod values;
use case::{Case, CLI};
use rattle_soroban::{compile, compile_unverified, verifier::verify};
use std::{fs, os::unix::fs::symlink, path::Path, process::Command};

const HELLO: &str = r#"#![no_std]
use soroban_sdk::{contract, contractimpl, Env, String, Vec, vec};

#[contract]
pub struct HelloContract;

#[contractimpl]
impl HelloContract {
    /// Greet the caller ☀
    pub fn hello(env: Env, to: String) -> Vec<String> {
        vec![&env, String::from_str(&env, "Hello"), to]
    }
}
"#;

const COUNTER: &str = r#"#![no_std]
use soroban_sdk::{contract,contractimpl,symbol_short,Symbol,Env};
const COUNT:Symbol=symbol_short!("COUNT");
#[contract]
pub struct Counter;
#[contractimpl]
impl Counter {
    pub fn get(e:Env)->u32 {
        e.storage().instance().get(&COUNT).unwrap_or(0)
    }
    pub fn increment(e:Env)->u32 {
        let mut count:u32=e.storage().instance().get(&COUNT).unwrap_or(0);
        count+=1;
        e.storage().instance().set(&COUNT,&count);
        count
    }
}"#;

fn run(c: &Case, args: &[&str], ok: bool) -> String {
    let out = Command::new(CLI)
        .current_dir(&c.0)
        .env("PATH", "")
        .arg("migrate")
        .args(args)
        .output()
        .unwrap();
    let report = format!(
        "{}{}",
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap()
    );
    assert_eq!(out.status.success(), ok, "{report}");
    report
}

fn project(path: &Path, name: &str, body: &str) {
    fs::create_dir_all(path.join("src")).unwrap();
    fs::write(
        path.join("Cargo.toml"),
        format!(
            "[package]\nname='{name}'\nversion='1.0.0'\n[dependencies]\nsoroban-sdk='30.1.0'\n"
        ),
    )
    .unwrap();
    fs::write(path.join("src/lib.rs"), body).unwrap();
}

#[test]
fn one_rust_file_keeps_docs_and_skips_test_only_modules() {
    let c = Case::new();
    let src = format!("{HELLO}\n#[cfg(test)]\nmod tests {{ fn unused(){{}} }}");
    fs::write(c.0.join("hello.rs"), &src).unwrap();
    let out = run(&c, &["hello.rs", "--out", "new contract"], true);
    assert!(out.contains("hello.rt"));
    let rt = fs::read_to_string(c.0.join("new contract/hello.rt")).unwrap();
    assert!(rt.contains("Greet the caller ☀"));
    assert!(rt.contains("ensures { result.len() == 2 }"), "{rt}");
    assert!(!rt.contains("mod tests"));
    assert_eq!(fs::read_to_string(c.0.join("hello.rs")).unwrap(), src);
    let module = compile(&rt, true).unwrap();
    assert_eq!(module.wasm, compile_unverified(HELLO).unwrap().wasm);
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn raw_keyword_exports_keep_their_rust_tokens_and_receive_rules_by_wire_name() {
    let c = Case::new();
    let src = r#"#![no_std]
use soroban_sdk::{contract, contractimpl};
#[contract] pub struct Quotes;
#[contractimpl] impl Quotes { pub fn r#match(r#type: u32) -> u32 { r#type } }"#;
    project(&c.0, "quotes", src);
    let out = run(&c, &[], true);
    assert!(!out.contains("Add verification rules"), "{out}");
    let rt = fs::read_to_string(c.0.join("rattle/quotes.rt")).unwrap();
    assert!(rt.contains("ensures { result == r#type }"), "{rt}");
    let module = compile(&rt, true).unwrap();
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
    assert_eq!(module.wasm, compile_unverified(src).unwrap().wasm);
}

#[test]
fn sdk_spec_ambiguities_stop_migration_before_writing_source() {
    let c = Case::new();
    let src = r#"#![no_std]
use soroban_sdk::{contract, contractimpl, Error};
type Reply = Option<Result<(), Error>>;
#[contract] pub struct Hooks;
#[contractimpl] impl Hooks { pub fn read() -> Reply { None } }"#;
    project(&c.0, "hooks", src);
    let out = run(&c, &[], false);
    assert!(out.contains("indistinguishable from None"), "{out}");
    assert!(!c.0.join("rattle").exists());
    assert_eq!(fs::read_to_string(c.0.join("src/lib.rs")).unwrap(), src);
}

#[test]
fn migrated_unit_outputs_preserve_the_sdk_spec_and_verify_as_empty_hooks() {
    let c = Case::new();
    let src = r#"#![no_std]
use soroban_sdk::{contract, contractimpl, Env};
#[contract]
pub struct Hooks;
#[contractimpl]
impl Hooks {
    pub fn implicit(_e: Env) {}
    #[allow(clippy::unused_unit)]
    pub fn explicit() -> () {}
    pub fn literal() -> () { () }
}"#;
    project(&c.0, "hooks", src);
    let out = run(&c, &[], true);
    assert!(!out.contains("Add verification rules"), "{out}");
    let rt = fs::read_to_string(c.0.join("rattle/hooks.rt")).unwrap();
    assert_eq!(rt.matches("reads {}").count(), 3, "{rt}");
    assert!(!rt.contains("clippy"));
    let module = compile(&rt, true).unwrap();
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
    let api = rattle_soroban::interface(&module.wasm, "Api").unwrap();
    assert!(api.source.contains("fn implicit();"));
    assert!(api.source.contains("fn explicit() -> ();"));
    assert!(api.source.contains("fn literal() -> ();"));
}

#[test]
fn a_counter_preserves_the_key_and_gets_read_and_write_rules() {
    let c = Case::new();
    project(&c.0, "example-counter", COUNTER);
    fs::write(
        c.0.join("build.rs"),
        "compile_error!(\"never execute me\");",
    )
    .unwrap();
    run(&c, &[], true);
    let rt = fs::read_to_string(c.0.join("rattle/example-counter.rt")).unwrap();
    assert!(rt.contains("modifies { instance[COUNT] }"), "{rt}");
    assert!(
        rt.contains("ensures { result == old(instance[COUNT]).unwrap_or(0) + 1 }"),
        "{rt}"
    );
    let module = compile(&rt, true).unwrap();
    assert_eq!(module.wasm, compile_unverified(COUNTER).unwrap().wasm);
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
    assert_eq!(fs::read_to_string(c.0.join("src/lib.rs")).unwrap(), COUNTER);
    assert!(!c.0.join("target").exists());
}

#[test]
fn local_macros_can_generate_an_entire_sdk_contract_during_migration() {
    let c = Case::new();
    let source = r#"#![no_std]
use soroban_sdk::{contract, contractimpl};
macro_rules! fees {
    ($name:ident, $price:literal) => {
        #[contract]
        pub struct $name;
        #[contractimpl]
        impl $name {
            pub fn price() -> u32 { $price }
        }
    }
}
fees!(Fees, 9);
"#;
    project(&c.0, "fees", source);
    let report = run(&c, &[], true);
    assert!(
        report.contains("Add verification rules for price"),
        "{report}"
    );
    let rt = fs::read_to_string(c.0.join("rattle/fees.rt")).unwrap();
    assert!(rt.contains("fees!(Fees, 9);") && rt.contains("macro_rules! fees"));
    assert_eq!(
        compile_unverified(&rt).unwrap().wasm,
        compile_unverified(source).unwrap().wasm
    );
    assert_eq!(fs::read_to_string(c.0.join("src/lib.rs")).unwrap(), source);
}

#[test]
fn pending_token_names_offer_review_questions_without_installing_policy() {
    let c = Case::new();
    let source = r#"#![no_std]
use soroban_sdk::{contract, contractimpl};
macro_rules! operations {
    ($ty:ident) => {
        #[contract] pub struct $ty;
        #[contractimpl]
        impl $ty {
            pub fn transfer_from() -> u32 { 1 }
            pub fn balance() -> u32 { 2 }
            pub fn get_approved() -> u32 { 3 }
            pub fn withdraw() -> u32 { 4 }
        }
    }
}
operations!(Review);
"#;
    project(&c.0, "review", source);
    let preview = run(&c, &["--dry-run"], true);
    for text in [
        "authority and aliasing",
        "identity",
        "required with renews",
        "rounding law",
    ] {
        assert!(preview.contains(text), "{preview}");
    }
    assert!(!c.0.join("rattle").exists());
    run(&c, &[], true);
    let rt = fs::read_to_string(c.0.join("rattle/review.rt")).unwrap();
    assert!(!rt.contains("rattle::proof") && !rt.contains("requires_auth"));
    assert!(compile(&rt, true).is_err());
    assert_eq!(
        compile_unverified(&rt).unwrap().wasm,
        compile_unverified(source).unwrap().wasm
    );
}

#[test]
fn a_workspace_respects_members_exclusions_and_custom_lib_paths() {
    let c = Case::new();
    fs::write(
        c.0.join("Cargo.toml"),
        "[workspace]\nmembers=['contracts/*','standalone']\nexclude=['contracts/skip']\n",
    )
    .unwrap();
    project(&c.0.join("contracts/first"), "first", HELLO);
    project(&c.0.join("contracts/skip"), "skip", "invalid");
    let dir = c.0.join("standalone");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname='counter'\n[lib]\npath='counter.rs'\n[dependencies]\nsoroban-sdk='30'\n",
    )
    .unwrap();
    fs::write(dir.join("counter.rs"), COUNTER).unwrap();
    let out = run(&c, &["Cargo.toml", "--dry-run"], true);
    assert!(
        out.contains("counter.rt") && out.contains("first.rt"),
        "{out}"
    );
    assert!(!c.0.join("rattle").exists());
    run(&c, &["."], true);
    assert!(c.0.join("rattle/counter.rt").is_file());
    assert!(c.0.join("rattle/first.rt").is_file());
    assert!(!c.0.join("rattle/skip.rt").exists());
}

#[test]
fn an_existing_output_tree_is_never_overwritten() {
    let c = Case::new();
    project(&c.0, "test", HELLO);
    fs::create_dir(c.0.join("rattle")).unwrap();
    fs::write(c.0.join("rattle/test.rt"), "work in progress").unwrap();
    assert!(run(&c, &[], false).contains("already exists"));
    assert_eq!(
        fs::read_to_string(c.0.join("rattle/test.rt")).unwrap(),
        "work in progress"
    );
}

#[test]
fn a_dangling_output_symlink_is_a_conflict() {
    let c = Case::new();
    project(&c.0, "test", HELLO);
    symlink("missing", c.0.join("rattle")).unwrap();
    assert!(run(&c, &[], false).contains("already exists"));
    assert!(!c.0.join("missing").exists());
}

#[test]
fn unsupported_workspace_members_leave_no_partial_result() {
    let c = Case::new();
    fs::write(
        c.0.join("Cargo.toml"),
        "[workspace]\nmembers=['a','b','d']\n",
    )
    .unwrap();
    project(&c.0.join("a"), "a", HELLO);
    project(&c.0.join("b"), "b", &format!("{HELLO}\nmod production;"));
    project(&c.0.join("d"), "d", "not Rust");
    let msg = run(&c, &[], false);
    assert!(
        msg.contains("b/src/lib.rs") && msg.contains("d/src/lib.rs"),
        "{msg}"
    );
    assert!(!c.0.join("rattle").exists());
}

#[test]
fn an_unrecognized_body_needs_a_human_rule() {
    let c = Case::new();
    project(&c.0,"test","#![no_std]\nuse soroban_sdk::*; #[contract] pub struct C; #[contractimpl] impl C{pub fn echo(n:u32)->u32{if n>10 {0}else{n}}}");
    let report = run(&c, &[], true);
    let rt = fs::read_to_string(c.0.join("rattle/test.rt")).unwrap();
    assert!(report.contains("echo"), "{report}");
    assert!(rt.contains("TODO"));
    assert!(compile_unverified(&rt).is_ok());
    assert!(compile(&rt, true)
        .err()
        .unwrap()
        .contains("needs a specification"));
}

#[test]
fn an_external_module_is_test_only_when_it_says_so() {
    let c = Case::new();
    project(&c.0, "demo", &format!("{HELLO}\nmod test;"));
    fs::write(c.0.join("src/test.rs"), "#![cfg(test)]\nfn check(){}").unwrap();
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/demo.rt")).unwrap();
    assert!(!text.contains("mod test"));
}

#[test]
fn an_external_production_module_called_test_is_not_lost() {
    let c = Case::new();
    project(&c.0, "demo", &format!("{HELLO}\nmod test;"));
    fs::write(c.0.join("src/test.rs"), "pub const MAX:u32=5;").unwrap();
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/demo.rt")).unwrap();
    assert!(text.contains("mod test {") && text.contains("pub const MAX:u32=5;"));
    compile(&text, true).unwrap();
}

#[test]
fn a_missing_test_module_is_not_assumed_to_be_optional() {
    let c = Case::new();
    project(&c.0, "demo", &format!("{HELLO}\nmod tests;"));
    assert!(run(&c, &[], false).contains("production module tests"));
}

#[test]
fn an_inline_production_module_is_preserved() {
    let c = Case::new();
    project(&c.0, "demo", &format!("{HELLO}\nmod test {{}}"));
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/demo.rt")).unwrap();
    assert!(text.contains("mod test {}"));
}

#[test]
fn test_methods_and_test_functions_are_left_in_rust() {
    let c = Case::new();
    let src = HELLO.replace(
        "/// Greet",
        "#[cfg(test)] pub fn helper() {}\n    /// Greet",
    );
    let src = format!("\u{feff}#![allow(dead_code)]\n{src}\n#[test] fn check(){{}}");
    project(&c.0, "demo", &src);
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/demo.rt")).unwrap();
    assert!(!text.contains("helper") && !text.contains("check()"));
    assert!(!text.contains("dead_code"));
    assert!(text.contains("☀"));
    compile(&text, true).unwrap();
}

#[test]
fn a_hybrid_workspace_includes_its_root_and_skips_non_sdk_utilities() {
    let c = Case::new();
    project(&c.0, "at-root", HELLO);
    let m = c.0.join("Cargo.toml");
    let body = fs::read_to_string(&m).unwrap();
    fs::write(&m, format!("{body}[workspace]\nmembers=['.','./utils']\n")).unwrap();
    fs::create_dir(c.0.join("utils")).unwrap();
    fs::write(c.0.join("utils/Cargo.toml"), "[package]\nname='other'\n").unwrap();
    let out = run(&c, &[], true);
    assert!(out.contains("Skip other"), "{out}");
    assert!(c.0.join("rattle/at-root.rt").is_file());
    assert!(!c.0.join("rattle/other.rt").exists());
}

#[test]
fn workspace_package_names_cannot_collide_ignoring_case() {
    let c = Case::new();
    fs::write(c.0.join("Cargo.toml"), "[workspace]\nmembers=['a','b']\n").unwrap();
    project(&c.0.join("a"), "share", HELLO);
    project(&c.0.join("b"), "SHARE", COUNTER);
    assert!(run(&c, &[], false).contains("Duplicate contract name"));
    assert!(!c.0.join("rattle").exists());
}

#[test]
fn a_package_name_cannot_control_the_destination() {
    let c = Case::new();
    project(&c.0, "../malicious", HELLO);
    assert!(run(&c, &[], false).contains("package name"));
    assert!(!c.0.join("malicious.rt").exists());
}

#[test]
fn a_library_path_cannot_follow_a_symlink_outside_the_package() {
    let c = Case::new();
    project(&c.0, "parent", HELLO);
    let child = c.0.join("child");
    fs::create_dir(&child).unwrap();
    fs::copy(c.0.join("Cargo.toml"), child.join("Cargo.toml")).unwrap();
    symlink("../src", child.join("src")).unwrap();
    assert!(run(&c, &["child"], false).contains("regular file under"));
    assert!(!child.join("rattle").exists());
}

#[test]
fn parent_workspace_members_are_rejected_before_reading_other_projects() {
    let c = Case::new();
    fs::write(c.0.join("Cargo.toml"), "[workspace]\nmembers=['../*']\n").unwrap();
    assert!(run(&c, &[], false).contains("under the workspace root"));
}

#[test]
fn recursive_globs_cannot_read_an_unbounded_tree() {
    let c = Case::new();
    fs::write(c.0.join("Cargo.toml"), "[workspace]\nmembers=['**']\n").unwrap();
    assert!(run(&c, &[], false).contains("one directory level"));
}

#[test]
fn unmatched_workspace_members_do_not_look_like_success() {
    let c = Case::new();
    fs::write(
        c.0.join("Cargo.toml"),
        "[workspace]\nmembers=['contracts/*']\n",
    )
    .unwrap();
    assert!(run(&c, &[], false).contains("No directories matched"));
}

#[test]
fn missing_manifests_name_the_path() {
    let c = Case::new();
    let msg = run(&c, &[], false);
    assert!(msg.contains("Cargo.toml"), "{msg}");
}

#[test]
fn invalid_manifests_identify_the_member() {
    let c = Case::new();
    fs::write(c.0.join("Cargo.toml"), "[workspace]\nmembers=['member']\n").unwrap();
    fs::create_dir(c.0.join("member")).unwrap();
    fs::write(c.0.join("member/Cargo.toml"), "[package").unwrap();
    let msg = run(&c, &[], false);
    assert!(msg.contains("member/Cargo.toml"), "{msg}");
}

#[test]
fn migrating_a_workspace_with_no_contracts_reports_that_nothing_migrated() {
    let c = Case::new();
    fs::write(c.0.join("Cargo.toml"), "[workspace]\n").unwrap();
    assert!(run(&c, &[], false).contains("No Rust SDK contracts found"));
}

#[test]
fn a_rust_file_must_contain_an_sdk_contract() {
    let c = Case::new();
    fs::write(c.0.join("misc.rs"), "fn helper() {}").unwrap();
    assert!(run(&c, &["misc.rs"], false).contains("#[contract]"));
}

#[test]
fn a_contract_with_no_implementation_is_not_a_valid_migration() {
    let c = Case::new();
    project(
        &c.0,
        "empty",
        "use soroban_sdk::*; #[contract] pub struct C;",
    );
    let msg = run(&c, &[], false);
    assert!(msg.contains("#[contractimpl]"), "{msg}");
}

#[test]
fn an_unrelated_file_is_not_parsed_as_a_manifest() {
    let c = Case::new();
    fs::write(c.0.join("Cargo.lock"), "").unwrap();
    assert!(run(&c, &["Cargo.lock"], false).contains("Rust source file"));
}

#[test]
fn the_output_directory_is_required_after_the_flag() {
    let c = Case::new();
    assert!(run(&c, &["--out"], false).contains("rattle-soroban migrate"));
}

#[test]
fn an_unsupported_flag_cannot_enable_an_overwrite() {
    let c = Case::new();
    assert!(run(&c, &["--force"], false).contains("rattle-soroban migrate"));
}

#[test]
fn direct_source_paths_may_have_spaces() {
    let c = Case::new();
    fs::write(c.0.join("My Greeting.rs"), HELLO).unwrap();
    run(&c, &["My Greeting.rs"], true);
    assert!(c.0.join("rattle/My Greeting.rt").is_file());
}

#[test]
fn a_shebang_is_removed_before_using_byte_offsets() {
    let c = Case::new();
    project(&c.0, "app", &format!("#!/usr/bin/env rust-script\n{HELLO}"));
    run(&c, &[], true);
    let rt = fs::read_to_string(c.0.join("rattle/app.rt")).unwrap();
    assert!(rt.contains("☀") && !rt.contains("rust-script"));
    compile(&rt, true).unwrap();
}

#[test]
fn a_bound_storage_handle_and_an_immutable_increment_keep_their_proofs() {
    let c = Case::new();
    let src = COUNTER
        .replace(
            "let mut count:u32=e.storage().instance()",
            "let store=e.storage().instance(); let current:u32=store",
        )
        .replace("count+=1;", "let count=current+1;")
        .replace("e.storage().instance().set", "store.set");
    project(&c.0, "counter", &src);
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/counter.rt")).unwrap();
    assert!(
        text.contains("ensures { result == old(instance[COUNT]).unwrap_or(0) + 1 }"),
        "{text}"
    );
    let module = compile(&text, true).unwrap();
    assert_eq!(module.wasm, compile_unverified(&src).unwrap().wasm);
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn an_increment_returning_the_previous_value_cannot_get_a_next_value_rule() {
    let c = Case::new();
    let src = COUNTER
        .replace("let mut count:", "let old:")
        .replace("count+=1;", "let count=old+1;")
        .replace("        count\n", "        old\n");
    project(&c.0, "counter", &src);
    let out = run(&c, &[], true);
    assert!(
        out.contains("Add verification rules for increment"),
        "{out}"
    );
    let text = fs::read_to_string(c.0.join("rattle/counter.rt")).unwrap();
    assert!(text.contains("TODO"));
    assert!(compile(&text, true).is_err());
}

#[test]
fn private_helpers_do_not_get_export_rules() {
    let c = Case::new();
    let src = HELLO.replace("/// Greet", "fn value()->u32 {2}\n    /// Greet");
    project(&c.0, "example", &src);
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/example.rt")).unwrap();
    assert!(text.contains("fn value()->u32 {2}"));
    assert_eq!(text.matches("reads {}").count(), 1);
}

#[test]
fn inherent_methods_cannot_capture_an_export_rule() {
    let c = Case::new();
    let method = "struct Value(u32); impl Value { pub fn hello(&self)->u32 {self.0} }";
    let src = HELLO.replace("#[contract]", &format!("{method}\n#[contract]"));
    project(&c.0, "example", &src);
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/example.rt")).unwrap();
    assert!(text.contains(method), "{text}");
    assert_eq!(text.matches("reads {}").count(), 1, "{text}");
    compile(&text, true).unwrap();
}

#[test]
fn a_non_contract_impl_is_not_turned_into_an_export() {
    let c = Case::new();
    project(
        &c.0,
        "example",
        &format!("{HELLO}\nimpl HelloContract {{ fn value()->u32 {{2}} }}"),
    );
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/example.rt")).unwrap();
    assert!(text.contains("impl HelloContract { fn value()->u32 {2} }"));
    assert_eq!(text.matches("reads {}").count(), 1);
    let module = compile(&text, true).unwrap();
    let names = wasmparser::Parser::new(0)
        .parse_all(&module.wasm)
        .find_map(|p| match p.unwrap() {
            wasmparser::Payload::ExportSection(s) => {
                Some(s.into_iter().map(|e| e.unwrap().name).collect::<Vec<_>>())
            }
            _ => None,
        })
        .unwrap();
    assert!(names.contains(&"hello") && !names.contains(&"value"));
}

#[test]
fn test_only_support_items_never_reach_the_compiler() {
    let c = Case::new();
    project(
        &c.0,
        "demo",
        &format!(
            "{HELLO}{}",
            r#"
        #[cfg(test)] use super::TestOnly;
        #[cfg(test)] const TestOnlyNumber:u32=1;
        #[cfg(test)] enum TestOnlyEnum { V }
        #[cfg(test)] trait TestOnlyTrait {}
        #[cfg(test)] type TestOnlyInt=u32;
        #[cfg(test)] macro_rules! TestOnlyMacro { () => { true }; }
    "#
        ),
    );
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/demo.rt")).unwrap();
    assert!(!text.contains("TestOnly"));
}

#[test]
fn unsupported_item_kinds_do_not_get_silently_deleted() {
    let c = Case::new();
    project(&c.0, "demo", &format!("{HELLO}\nstatic UNKNOWN:u32=0;"));
    let msg = run(&c, &[], false);
    assert!(msg.contains("UNKNOWN"), "{msg}");
    assert!(!c.0.join("rattle").exists());
}

#[test]
fn an_unknown_project_path_reports_the_requested_location() {
    let c = Case::new();
    let out = run(&c, &["missing-source"], false);
    assert!(out.contains("Cannot open missing-source"), "{out}");
}

#[test]
fn a_non_utf8_manifest_is_reported_without_touching_the_tree() {
    let c = Case::new();
    fs::write(c.0.join("Cargo.toml"), [0xff, 0xfe]).unwrap();
    let out = run(&c, &[], false);
    assert!(
        out.contains("Cannot read") && out.contains("Cargo.toml"),
        "{out}"
    );
    assert!(!c.0.join("rattle").exists());
}

fn examples() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("host/public.tsv")
        .lines()
        .map(|s| s.split_once('\t').unwrap())
}

#[test]
fn migration_preserves_the_unannotated_rust_input_of_every_public_example() {
    let c = Case::new();
    fs::write(
        c.0.join("Cargo.toml"),
        "[workspace]\nmembers=['examples/*']\n",
    )
    .unwrap();
    for (name, file) in examples() {
        let rust = plain(&fs::read_to_string(Path::new("..").join(file)).unwrap());
        project(&c.0.join("examples").join(name), name, &rust);
    }
    run(&c, &[], true);
    for (name, _) in examples() {
        let migrated = fs::read_to_string(c.0.join(format!("rattle/{name}.rt"))).unwrap();
        let input = fs::read_to_string(c.0.join("examples").join(name).join("src/lib.rs")).unwrap();
        // A Rattle loop bound affects executable code. The comparison is to
        // the actual Rust input, which never contained a Rattle loop bound.
        let result = compile_unverified(&migrated).unwrap().wasm;
        let expected = compile_unverified(&input).unwrap().wasm;
        assert!(result == expected, "{name}: migration changed the program");
    }
}

#[test]
fn external_modules_are_excluded_by_cfg_test_regardless_of_their_name() {
    let c = Case::new();
    project(&c.0, "demo", &format!("{HELLO}\nmod proptest;"));
    fs::write(
        c.0.join("src/proptest.rs"),
        "//! Suite\n#![cfg(test)]\nfn check(){}",
    )
    .unwrap();
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/demo.rt")).unwrap();
    assert!(!text.contains("mod proptest"));
}

#[test]
fn lint_allowances_do_not_become_specification_attributes() {
    let c = Case::new();
    let code = HELLO
        .replace("pub fn hello", "#[allow(non_snake_case)] pub fn hello")
        .replace("#[contract]", "#[allow(dead_code)] #[contract]");
    project(&c.0, "demo", &code);
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/demo.rt")).unwrap();
    assert!(!text.contains("#[allow"));
    assert!(text.contains("Greet the caller"));
    assert!(compile(&text, true).is_ok());
}

#[test]
fn lint_levels_are_removed_after_cfg_selection_across_module_boundaries() {
    let c = Case::new();
    let source = HELLO
        .replace("#![no_std]", "#![no_std]\n#![forbid(unsafe_code)]")
        .replace(
            "#[contract]",
            r#"#[cfg_attr(not(test), warn(missing_docs), doc = "Lookup contract.")]
mod remote;
#[contract]"#,
        )
        .replace("pub fn hello", "#[deny(unused_must_use)] pub fn hello");
    project(&c.0, "demo", &source);
    let body = r#"//! External service used by clients.
#![allow(dead_code)]
use soroban_sdk::{contractclient, Env};
#[expect(unused)]
#[contractclient(name = "Other")]
pub trait Api {
    #[allow(clippy::too_many_arguments)]
    fn lookup(env: Env, key: u32) -> u32;
}
#[cfg(test)]
#[warn(missing_docs)]
mod deliberately_absent;
"#;
    fs::write(c.0.join("src/remote.rs"), body).unwrap();
    run(&c, &[], true);
    let output = fs::read_to_string(c.0.join("rattle/demo.rt")).unwrap();
    for unexpected in [
        "forbid(",
        "deny(",
        "warn(",
        "allow(",
        "expect(",
        "deliberately_absent",
    ] {
        assert!(!output.contains(unexpected), "{output}");
    }
    for expected in [
        "Lookup contract.",
        "External service",
        "Greet the caller",
        "contractclient",
        "fn lookup",
    ] {
        assert!(output.contains(expected), "{output}");
    }
    let plain = compile_unverified(HELLO).unwrap().wasm;
    assert_eq!(compile_unverified(&output).unwrap().wasm, plain);
    assert_eq!(fs::read_to_string(c.0.join("src/lib.rs")).unwrap(), source);
    assert_eq!(fs::read_to_string(c.0.join("src/remote.rs")).unwrap(), body);
}

#[test]
fn production_modules_become_a_reviewable_standalone_contract() {
    let c = Case::new();
    project(
        &c.0,
        "fees",
        r#"#![no_std]
use soroban_sdk::{contract, Env};
mod model;
mod policy;
#[contract] pub struct Fees;
"#,
    );
    fs::create_dir_all(c.0.join("src/model")).unwrap();
    fs::write(
        c.0.join("src/model.rs"),
        "//! Price lookup.\npub(crate) mod limits;",
    )
    .unwrap();
    fs::write(
        c.0.join("src/model/limits.rs"),
        "/// Whole units.\npub const FLOOR:u32=8;",
    )
    .unwrap();
    fs::create_dir_all(c.0.join("src/policy")).unwrap();
    fs::write(
        c.0.join("src/policy/mod.rs"),
        r#"
        use soroban_sdk::contractimpl;
        use super::{Fees,Env};
        use crate::model::limits::FLOOR as MIN;
        #[contractimpl]
        impl Fees {
            /// Lower limit.
            pub fn minimum(_:Env)->u32 { MIN }
        }
        #[cfg(test)] mod missing;
    "#,
    )
    .unwrap();
    fs::write(c.0.join("build.rs"), "compile_error!(\"must not run\");").unwrap();
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/fees.rt")).unwrap();
    assert!(
        text.contains("Whole units.")
            && text.contains("Price lookup.")
            && text.contains("Lower limit.")
    );
    assert!(!text.contains("missing") && !c.0.join("target").exists());
    assert!(text.contains("ensures { result == MIN }"), "{text}");
    let module = compile(&text, true).unwrap();
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
    assert_eq!(
        fs::read_to_string(c.0.join("src/model.rs")).unwrap(),
        "//! Price lookup.\npub(crate) mod limits;"
    );
}

#[test]
fn local_trait_defaults_and_receivers_do_not_capture_sdk_clauses() {
    let c = Case::new();
    project(
        &c.0,
        "fees",
        r#"#![no_std]
        use soroban_sdk::{contract,contracttrait,contractimpl};
        struct Reserve(u32);
        trait Internal {
            fn remaining(&self)->u32;
            fn limit()->u32 { 3 }
        }
        impl Internal for Reserve {
            fn remaining(&self)->u32 { self.0 }
        }
        #[contract] pub struct Fees;
        #[contracttrait] pub trait Published {
            fn limit()->u32 { 10 }
        }
        #[contractimpl(contracttrait)] impl Published for Fees {}
        #[contractimpl] impl Fees {
            pub fn remaining()->u32 { 7 }
        }"#,
    );
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/fees.rt")).unwrap();
    assert_eq!(text.matches("ensures {").count(), 2, "{text}");
    assert!(text.contains("result == 10") && text.contains("result == 7"));
    assert!(text.contains("fn limit()->u32 { 3 }"));
    assert!(text.contains("fn remaining(&self)->u32 { self.0 }"));
    let module = compile(&text, true).unwrap();
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn migrations_handle_implementation_overrides_and_inherited_defaults_once() {
    let c = Case::new();
    project(
        &c.0,
        "fees",
        r#"#![no_std]
        use soroban_sdk::{contract,contracttrait,contractimpl};
        #[contract] pub struct Fees;
        #[contracttrait]
        pub trait Base {
            fn variable()->u32;
            fn fixed()->u32 { 3 }
            fn other()->u32 { 99 }
        }
        #[contractimpl(contracttrait)]
        impl Base for Fees {
            fn variable()->u32 { 1 }
            fn other()->u32 { 2 }
        }"#,
    );
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/fees.rt")).unwrap();
    assert_eq!(text.matches("ensures {").count(), 3);
    assert!(text.contains("result == 3") && !text.contains("result == 99"));
    let module = compile(&text, true).unwrap();
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn external_modules_must_have_one_local_regular_source() {
    for case in [
        "missing",
        "ambiguous",
        "external",
        "redirect",
        "path",
        "test_only",
    ] {
        let c = Case::new();
        let suffix = if case == "path" {
            "#[path=\"../no.rs\"] mod math;"
        } else {
            "mod math;"
        };
        project(&c.0, "demo", &format!("{HELLO}\n{suffix}"));
        let entry = c.0.join("src/math.rs");
        let expected = match case {
            "ambiguous" => {
                fs::create_dir(c.0.join("src/math")).unwrap();
                fs::write(c.0.join("src/math/mod.rs"), "").unwrap();
                fs::write(&entry, "").unwrap();
                "exactly one production module"
            }
            "external" => {
                fs::write(c.0.join("other.rs"), "").unwrap();
                symlink("../other.rs", &entry).unwrap();
                "regular file under"
            }
            "redirect" => {
                symlink("lib.rs", &entry).unwrap();
                "redirected module"
            }
            "path" => "Unsupported production module",
            "test_only" => {
                fs::write(c.0.join("src/lib.rs"), "#![cfg(test)]").unwrap();
                "test-only crate"
            }
            _ => "exactly one production module",
        };
        let report = run(&c, &[], false);
        assert!(report.contains(expected), "{case}: {report}");
        assert!(!c.0.join("rattle").exists());
    }
}

#[test]
fn migrating_an_account_visits_associated_types_and_the_reserved_export() {
    let c = Case::new();
    project(
        &c.0,
        "account",
        &crate::plain(include_str!("parity/account/contract.rt")),
    );
    run(&c, &[], true);
    let rt = fs::read_to_string(c.0.join("rattle/account.rt")).unwrap();
    assert!(rt.contains("type Signature") && rt.contains("fn __check_auth"));
    compile_unverified(&rt).unwrap();
}

#[path = "migration/imports.rs"]
mod imports;

#[path = "migration/dependencies.rs"]
mod dependencies;

#[path = "migration/features.rs"]
mod features;
