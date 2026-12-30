//! Local libraries are linked as source, never built or executed.
use super::*;

const LIB: &str = r#"#![no_std]
use soroban_sdk::contractclient;
#[contractclient(name="RatesClient")]
pub trait Rates{fn price(n:u32)->u32;}
pub const UNIT:u32=7;
pub mod math { pub fn fee(n:u32)->u32{n + crate::UNIT} }
"#;
const SOURCE: &str = r#"#![no_std]
use soroban_sdk::{contract,contractimpl,Env,Address};
use shared_rates::{RatesClient,Rates};
use shared_rates::math as calculator;
#[contract]pub struct Local;
#[contractimpl]impl Rates for Local{
    fn price(n:u32)->u32{calculator::fee(n)}
}
#[contractimpl]impl Local{
    pub fn load(e:Env, other:Address,n:u32)->u32 {RatesClient::new(&e,&other).price(&n)}
}
"#;

fn add(path: &Path, dependency: &str) {
    let manifest = path.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, format!("{text}{dependency}\n")).unwrap();
}

fn workspace() -> Case {
    let c = Case::new();
    fs::write(c.0.join("Cargo.toml"),"[workspace]\nmembers=['rates','guest']\n[workspace.dependencies]\nshared-rates={package='fees',path='./rates'}\n").unwrap();
    project(&c.0.join("rates"), "fees", LIB);
    project(&c.0.join("guest"), "shop", SOURCE);
    add(&c.0.join("guest"), "shared-rates={workspace=true}");
    c
}

// Keep the implicit library target on shop. A dependency edge from a
// command-line tool would otherwise hide the contract from discovery.
fn with_sdk_tool(package: &str, targets: &str, source: &str) -> Case {
    let c = workspace();
    let manifest = c.0.join("Cargo.toml");
    let workspace = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, workspace.replace("'guest'", "'guest','tool'")).unwrap();
    let tool = c.0.join("tool");
    let file = tool.join(source);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        file,
        r#"fn main() {
        let e = soroban_sdk::Env::default();
        println!("{}", e.ledger().sequence());
    }"#,
    )
    .unwrap();
    fs::write(
        tool.join("Cargo.toml"),
        format!(
            r#"[package]
name="commands"
version="1.0.0"
edition="2021"
{package}
[dependencies]
soroban-sdk={{version="30.1.0", features=["testutils"]}}
shop={{path="../guest"}}
{targets}
"#
        ),
    )
    .unwrap();
    fs::write(tool.join("build.rs"), "compile_error!(\"do not execute\");").unwrap();
    c
}

#[test]
fn mixed_workspace_omits_sdk_binaries_before_following_dependencies() {
    for (package, targets, source) in [
        ("", "", "src/main.rs"),
        ("", "", "src/bin/client.rs"),
        ("", "", "src/bin/client/main.rs"),
        (
            "autobins=false",
            "[[bin]]\nname='driver'\npath='tool.rs'",
            "tool.rs",
        ),
        (
            "",
            "[[bin]]\nname='driver'\npath='src/driver.rs'",
            "src/driver.rs",
        ),
        ("autolib=false", "", "src/main.rs"),
    ] {
        let c = with_sdk_tool(package, targets, source);
        if package == "autolib=false" {
            fs::write(
                c.0.join("tool/src/lib.rs"),
                "compile_error!(\"not a target\");",
            )
            .unwrap();
        }
        let report = run(&c, &[], true);
        assert!(
            report.contains("Skip commands (binary targets only)"),
            "{report}"
        );
        assert!(report.contains("Created 1 contract"), "{report}");
        let body = fs::read_to_string(c.0.join("rattle/shop.rt")).unwrap();
        assert!(body.contains("crate::__rattle_dep0::UNIT"));
        compile_unverified(&body).unwrap();
        assert!(!c.0.join("target").exists());
        assert!(!c.0.join("tool/target").exists());
    }
}

#[test]
fn mixed_workspace_respects_explicit_selection_and_never_substitutes_a_guest() {
    let c = with_sdk_tool("", "", "src/main.rs");
    let msg = run(&c, &["--package", "commands"], false);
    assert!(
        msg.contains("commands has binary targets but no library"),
        "{msg}"
    );
    assert!(!c.0.join("rattle").exists());
    let msg = run(&c, &["--package", "shop"], true);
    assert!(!msg.contains("Skip commands"), "{msg}");
    assert!(c.0.join("rattle/shop.rt").is_file());
}

#[test]
fn mixed_workspace_cannot_link_a_disabled_implicit_library_from_a_tool() {
    let c = workspace();
    let rates = c.0.join("rates");
    let manifest = rates.join("Cargo.toml");
    let spec = fs::read_to_string(&manifest).unwrap();
    fs::write(
        manifest,
        spec.replace("[package]", "[package]\nautolib=false"),
    )
    .unwrap();
    fs::write(rates.join("src/main.rs"), "fn main() {}").unwrap();
    let msg = run(&c, &[], false);
    assert!(
        msg.contains("autolib=false") && msg.contains("rates"),
        "{msg}"
    );
    assert!(!c.0.join("rattle").exists());
    add(&rates, "[lib]\npath='src/lib.rs'");
    assert!(run(&c, &[], true).contains("Created 1 contract"));
}

#[test]
fn mixed_workspace_retains_implicit_and_custom_guest_libraries_alongside_bins() {
    for (targets, path) in [
        ("", "src/lib.rs"),
        ("[lib]\npath='guest.rs'\ncrate-type=['cdylib']", "guest.rs"),
    ] {
        let c = with_sdk_tool("", targets, "src/main.rs");
        // The program now also contains a contract. It no longer needs
        // the other guest as a dependency.
        let manifest = c.0.join("tool/Cargo.toml");
        let spec = fs::read_to_string(&manifest).unwrap();
        fs::write(&manifest, spec.replace("shop={path=\"../guest\"}", "")).unwrap();
        fs::write(c.0.join("tool").join(path), HELLO).unwrap();
        let report = run(&c, &[], true);
        assert!(report.contains("Created 2 contract"), "{report}");
        let body = fs::read_to_string(c.0.join("rattle/commands.rt")).unwrap();
        assert_eq!(
            compile_unverified(&body).unwrap().wasm,
            compile_unverified(HELLO).unwrap().wasm
        );
    }
}

#[test]
fn mixed_workspace_preserves_errors_on_broken_or_redirected_library_targets() {
    for (package, targets, source, missing) in [
        (
            "",
            "[lib]\ncrate-type=['cdylib']",
            "src/main.rs",
            "src/lib.rs",
        ),
        (
            "autolib=false",
            "[lib]\npath='absent.rs'",
            "src/main.rs",
            "absent.rs",
        ),
        ("autobins=false", "", "src/main.rs", "src/lib.rs"),
        ("", "", "src/bin/.hidden.rs", "src/lib.rs"),
        ("", "", "src/bin/missing/helper.rs", "src/lib.rs"),
        ("", "", "src/other.rs", "src/lib.rs"),
        ("", "", "unrelated.rs", "src/lib.rs"),
    ] {
        let c = with_sdk_tool(package, targets, source);
        let report = run(&c, &[], false);
        assert!(
            report.contains("Cannot find") && report.contains(missing),
            "{report}"
        );
        assert!(!c.0.join("rattle").exists());
    }
    let c = with_sdk_tool("", "", "src/main.rs");
    symlink("main.rs", c.0.join("tool/src/lib.rs")).unwrap();
    let report = run(&c, &[], false);
    assert!(report.contains("redirected package file"), "{report}");
    assert!(!c.0.join("rattle").exists());
}

#[test]
fn a_client_library_keeps_crate_paths_and_needs_no_build_scripts() {
    let c = workspace();
    fs::write(
        c.0.join("rates/build.rs"),
        "compile_error!(\"never execute\");",
    )
    .unwrap();
    let report = run(&c, &[], true);
    assert!(report.contains("Created 1 contract"));
    let body = fs::read_to_string(c.0.join("rattle/shop.rt")).unwrap();
    assert!(body.contains("crate::__rattle_dep0::UNIT"));
    assert!(!body.contains("shared_rates"));
    let wasm = compile_unverified(&body).unwrap().wasm;
    assert!(rattle_soroban::client(&wasm, "Shop")
        .unwrap()
        .contains("fn price"));
}

#[test]
fn two_paths_to_one_library_do_not_duplicate_types_or_code() {
    let c = workspace();
    let base = &c.0;
    let helper = base.join("business");
    project(
        &helper,
        "business",
        r#"use ::local::math;
        pub fn priced(x:u32)->u32{ math::fee(::local::UNIT+x) }"#,
    );
    add(&helper, "local={path='../rates',package='fees'}");
    add(&base.join("guest"), "business={path='../business'}");
    let src = SOURCE
        .replace(
            "use shared_rates::math as calculator;",
            "use {business,shared_rates::math as calculator};",
        )
        .replace("calculator::fee(n)", "business::priced(calculator::fee(n))");
    fs::write(base.join("guest/src/lib.rs"), src).unwrap();
    run(&c, &[], true);
    let body = fs::read_to_string(base.join("rattle/shop.rt")).unwrap();
    assert_eq!(body.matches("pub trait Rates").count(), 1);
    assert!(body.contains("as business"));
    compile_unverified(&body).unwrap();
}

#[test]
fn local_links_refuse_mismatches_cycles_and_paths_outside_the_workspace() {
    for (entry, e) in [
        ("local={path='../rates'}", "Expected package local"),
        ("fees={path='../rates'}", "Cyclic dependency"),
        ("outside={path='../..'}", "under the workspace"),
        ("absolute={path='/'}", "under the workspace"),
        ("redirect={path='../link'}", "without symlinks"),
        ("invalid={path='../Cargo.toml'}", "without symlinks"),
        (
            "shared_rates={package='fees',path='../rates'}",
            "invalid local crate name",
        ),
    ] {
        let c = workspace();
        symlink("rates", c.0.join("link")).unwrap();
        let member = if e.starts_with("Cyclic") {
            "rates"
        } else {
            "guest"
        };
        add(&c.0.join(member), entry);
        assert!(run(&c, &[], false).contains(e), "{entry}");
        assert!(!c.0.join("rattle").exists());
    }
}

#[test]
fn expanded_graphs_have_a_finite_budget() {
    let c = workspace();
    let mut user = c.0.join("guest");
    for i in 0..65 {
        let name = format!("lib{i}");
        let path = c.0.join(&name);
        project(&path, &name, "pub fn f(){}");
        add(&user, &format!("{name}={{path='../{name}'}}"));
        user = path;
    }
    assert!(run(&c, &[], false).contains("64 local dependencies"));
}

#[test]
fn a_referenced_cdylib_keeps_its_own_contract_and_alias_imports() {
    let c = workspace();
    add(&c.0.join("rates"), "[lib]\ncrate-type=['rlib','cdylib']");
    let helper=format!("{LIB}\n#[contract] pub struct Prices;\n#[contractimpl] impl Prices {{pub fn unit()->u32{{UNIT}}}}");
    fs::write(c.0.join("rates/src/lib.rs"), helper).unwrap();
    let guest = SOURCE.replace(
        "use shared_rates::{",
        "use shared_rates as lib;\nuse lib::{",
    );
    fs::write(c.0.join("guest/src/lib.rs"), guest).unwrap();
    let report = run(&c, &[], true);
    assert!(report.contains("Created 2 contract"), "{report}");
    let body = fs::read_to_string(c.0.join("rattle/shop.rt")).unwrap();
    assert!(body.contains("use crate::__rattle_dep0 as lib"));
    compile_unverified(&body).unwrap();
    let rates = fs::read_to_string(c.0.join("rattle/fees.rt")).unwrap();
    assert!(
        rattle_soroban::client(&compile_unverified(&rates).unwrap().wasm, "Prices")
            .unwrap()
            .contains("fn unit")
    );
}

#[test]
fn a_standalone_manifest_can_inherit_the_external_sdk() {
    let c = Case::new();
    project(&c.0, "shop", HELLO);
    let path = c.0.join("Cargo.toml");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, original.replace("'30.1.0'", "{workspace=true}")).unwrap();
    assert!(run(&c, &[], true).contains("Created 1 contract"));
}

#[test]
fn an_unqualified_glob_cannot_introduce_a_dependency_as_the_root() {
    let c = workspace();
    fs::write(
        c.0.join("guest/src/lib.rs"),
        SOURCE.replace("use shared_rates::{", "use *;\nuse shared_rates::{"),
    )
    .unwrap();
    let err = run(&c, &[], false);
    assert!(err.contains("glob imports need a source module"), "{err}");
}

#[test]
fn a_local_crate_cannot_redirect_its_manifest_or_source() {
    for file in ["Cargo.toml", "src/lib.rs"] {
        let c = workspace();
        let source = c.0.join("rates").join(file);
        let other = source.with_extension("redirect");
        fs::rename(&source, &other).unwrap();
        symlink(&other, &source).unwrap();
        let err = run(&c, &[], false);
        assert!(err.contains("redirected package file"), "{err}");
    }
}

#[test]
fn schema_getters_preserve_cargo_library_names_across_renamed_dependencies() {
    let c = workspace();
    let guest = c.0.join("guest");
    let rates = c.0.join("rates");
    project(
        &rates,
        "fees",
        r#"#![no_std]
        pub mod network {
            use soroban_sdk::contracttype;
            #[contracttype] pub struct Rate { pub value:u32 }
        }"#,
    );
    add(&rates, "[lib]\nname='exchange'");
    project(
        &guest,
        "lot-market",
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,contracttype,Bytes,Env};
        use shared_rates::network::Rate;
        #[contracttype] pub struct Lot { pub rate:Rate }
        #[contract] pub struct Market;
        #[contractimpl] impl Market {
            pub fn schema(e:Env)->Bytes { Bytes::from_slice(&e,&Lot::spec_xdr()) }
        }"#,
    );
    add(&guest, "shared-rates={workspace=true}");
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/lot-market.rt")).unwrap();
    assert!(text.contains("#![crate_name = \"lot_market\"]"), "{text}");
    assert!(text.contains("#![crate_name = \"exchange\"]"), "{text}");
    let wasm = compile_unverified(&text).unwrap().wasm;
    for path in ["::lot_market::Lot", "::exchange::network::Rate"] {
        assert!(wasm.windows(path.len()).any(|s| s == path.as_bytes()));
    }
}

#[test]
fn schema_getters_preserve_explicit_names_and_do_not_guess_for_single_sources() {
    let c = Case::new();
    let src = &*crate::plain(include_str!("../parity/schemas/contract.rt"));
    project(&c.0, "reference-schemas", src);
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/reference-schemas.rt")).unwrap();
    assert_eq!(text.matches("crate_name").count(), 1);
    let wasm = compile_unverified(&text).unwrap().wasm;
    assert_eq!(wasm, compile_unverified(src).unwrap().wasm);
    let raw = src.replace("#![crate_name = \"reference_schemas\"]", "");
    fs::write(c.0.join("plain.rs"), raw).unwrap();
    let report = run(&c, &["plain.rs", "--out", "out"], false);
    assert!(report.contains("crate_name"), "{report}");
}
