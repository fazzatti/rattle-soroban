//! The migration command selects a release guest without invoking Cargo.
//! The fixture runner clears PATH to catch accidental compiler or script use.
use super::*;

fn add(dir: &Path, extra: &str) {
    let path = dir.join("Cargo.toml");
    let src = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{src}{extra}\n")).unwrap();
}

fn migrate(c: &Case, dir: &str, flags: &[&str], package: &str) -> String {
    let mut args = vec!["--out", dir];
    args.extend_from_slice(flags);
    run(c, &args, true);
    fs::read_to_string(c.0.join(dir).join(format!("{package}.rt"))).unwrap()
}

const MODES: &str = r#"#![cfg_attr(not(test), no_std)]
use soroban_sdk::{contract,contractimpl};
#[cfg_attr(target_family="wasm", contract)]
pub struct App;
#[cfg_attr(all(), cfg_attr(not(any(test,doc)), contractimpl))]
impl App {
    #[cfg(feature="write")] pub fn live()->u32{11}
    #[cfg(not(feature="write"))] pub fn read()->u32{22}
    #[cfg(all(feature="one",feature="two"))] pub fn pair()->u32{33}
    pub fn enabled()->bool{cfg!(feature="default",)}
}"#;

const OPTIONS: &str = r#"[features]
default=["full"]
full=["write", "looped"]
looped=["full"]
write=[]
one=[]
two=[]
"#;

#[test]
fn defaults_transitive_features_and_comma_or_space_lists_select_the_guest() {
    let c = Case::new();
    project(&c.0, "demo", MODES);
    add(&c.0, OPTIONS);
    for (name, flags, method, default, pair) in [
        ("normal", vec![], "live", true, false),
        ("read", vec!["--no-default-features"], "read", false, false),
        (
            "selected",
            vec!["--features", "one, two full", "--no-default-features"],
            "live",
            false,
            true,
        ),
        ("all", vec!["--all-features"], "live", true, true),
        (
            "qualified",
            vec![
                "--package",
                "demo",
                "--no-default-features",
                "--features",
                "demo/default",
            ],
            "live",
            true,
            false,
        ),
    ] {
        let rt = migrate(&c, name, &flags, "demo");
        assert!(!rt.contains("cfg"), "{rt}");
        let value = if method == "live" { 11 } else { 22 };
        let pair = if pair { "pub fn pair()->u32{33}" } else { "" };
        let expected = format!(
            r#"#![no_std]
use soroban_sdk::{{contract,contractimpl}};
#[contract] pub struct App;
#[contractimpl] impl App {{
    pub fn {method}()->u32{{{value}}}
    {pair}
    pub fn enabled()->bool{{{default}}}
}}"#
        );
        assert_eq!(
            compile_unverified(&rt).unwrap().wasm,
            compile_unverified(&expected).unwrap().wasm,
            "{name}"
        );
    }
    assert_eq!(fs::read_to_string(c.0.join("src/lib.rs")).unwrap(), MODES);
    assert!(!c.0.join("target").exists());
}

#[test]
fn cfg_selects_a_type_alias_and_removes_lints_from_the_live_alias() {
    let c = Case::new();
    project(
        &c.0,
        "modes",
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl};
        #[cfg(feature="wide")]
        #[allow(dead_code)]
        type Count=u64;
        #[cfg(not(feature="wide"))]
        #[allow(dead_code)]
        type Count=u32;
        #[contract]pub struct Counter;
        #[contractimpl]impl Counter{
            pub fn reading()->Count{7}
        }"#,
    );
    add(&c.0, "[features]\nwide=[]");
    for (name, flags, word) in [
        ("narrow", vec![], "u32"),
        ("wide", vec!["--features", "wide"], "u64"),
    ] {
        let rt = migrate(&c, name, &flags, "modes");
        assert_eq!(rt.matches("type Count").count(), 1, "{rt}");
        assert!(rt.contains(&format!("type Count={word};")), "{rt}");
        assert!(!rt.contains("dead_code"), "{rt}");
        let expected = format!(
            "#![no_std] use soroban_sdk::{{contract,contractimpl}};
             #[contract]pub struct Counter;
             #[contractimpl]impl Counter{{pub fn reading()->{word}{{7}}}}"
        );
        assert_eq!(
            compile_unverified(&rt).unwrap().wasm,
            compile_unverified(&expected).unwrap().wasm
        );
    }
}

#[test]
fn options_are_validated_before_any_output_is_written() {
    let c = Case::new();
    project(&c.0, "demo", HELLO);
    for (args, expected) in [
        (vec!["--package", "other"], "No Soroban package"),
        (vec!["--package", "--features"], "Missing value"),
        (vec!["--features", " "], "Missing value"),
        (vec!["--features", "oops,,yes"], "comma or space"),
        (vec!["--features", "demo/unknown"], "Unknown feature"),
        (vec!["--features", "dep:helper"], "Invalid feature"),
        (vec!["--features", "x?/y"], "Invalid feature"),
        (vec!["--features", "x/y/z"], "Invalid feature"),
        (vec!["--features", "/x"], "Invalid feature"),
        (vec!["--features", "x/"], "Invalid feature"),
        (
            vec!["--features", "one", "--features", "two"],
            "Duplicate migration option",
        ),
        (
            vec!["--all-features", "--no-default-features"],
            "Use --all-features alone",
        ),
        (
            vec!["--features", "one", "--all-features"],
            "Use --all-features alone",
        ),
        (
            vec!["src/lib.rs", "--all-features"],
            "Select a Cargo manifest",
        ),
    ] {
        let report = run(&c, &args, false);
        assert!(report.contains(expected), "{args:?}: {report}");
    }
    assert!(!c.0.join("rattle").exists());
}

#[test]
fn qualified_features_and_package_selection_use_independent_guest_graphs() {
    let c = Case::new();
    fs::write(
        c.0.join("Cargo.toml"),
        "[workspace]\nmembers=['first','second']\n",
    )
    .unwrap();
    for name in ["first", "second"] {
        let dir = c.0.join(name);
        project(&dir, name, MODES);
        add(&dir, OPTIONS);
    }
    let first = migrate(
        &c,
        "both",
        &["--no-default-features", "--features", "first/full"],
        "first",
    );
    let second = fs::read_to_string(c.0.join("both/second.rt")).unwrap();
    assert!(first.contains("fn live(") && second.contains("fn read("));
    fs::write(c.0.join("first/src/lib.rs"), "invalid").unwrap();
    let only = migrate(&c, "selected", &["--package", "second"], "second");
    assert!(only.contains("fn live(") && !c.0.join("selected/first.rt").exists());
}

#[test]
fn release_target_and_conditions_choose_only_the_production_modules() {
    let c = Case::new();
    project(
        &c.0,
        "app",
        r#"#![cfg_attr(not(test),no_std, allow(dead_code))]
use soroban_sdk::contract;
#[cfg_attr(test, path="not_here.rs")]
#[cfg(all(
    target_arch="wasm32", target_os="none", target_family="wasm",
    target_vendor="unknown", target_abi="", target_env="", panic="abort",
    target_endian="little", target_pointer_width="32", target_has_atomic="ptr",
    target_feature="mutable-globals", not(any(test,unix,windows,doctest,doc,proc_macro)),
    any(false,true), all(), not(any()), any(custom,true), not(all(other,test)),
))]
mod production;
#[cfg_attr(true, cfg(false))]
mod missing;
#[cfg(unresolved)] #[cfg(test)] mod disabled;
#[cfg(feature="inactive")] mod unused;
#[contract] pub struct App;
"#,
    );
    fs::write(
        c.0.join("src/production.rs"),
        r#"#![cfg(target_arch="wasm32")]
use soroban_sdk::contractimpl;
use super::App;
#[cfg_attr(not(test), doc = "Live guest ☀")]
#[contractimpl] impl App {
    #[cfg(all(test,debug_assertions))] pub fn unavailable()->u32{0}
    pub fn guest()->bool { cfg!(all(not(test),target_os="none")) }
    pub fn debug()->bool { cfg!(debug_assertions) }
}"#,
    )
    .unwrap();
    fs::write(
        c.0.join("build.rs"),
        r#"fn main(){ std::fs::write("executed", "yes").unwrap(); }"#,
    )
    .unwrap();
    let rt = migrate(&c, "release", &[], "app");
    for suppressed in [
        "cfg",
        "unused",
        "missing",
        "disabled",
        "unavailable",
        "dead_code",
        "not_here",
    ] {
        assert!(!rt.contains(suppressed), "{rt}");
    }
    assert!(
        rt.contains("Live guest ☀") && rt.contains("{ true }") && rt.contains("{ false }"),
        "{rt}"
    );
    assert!(!c.0.join("executed").exists());
    add(&c.0, "[profile.release]\ndebug-assertions=true");
    let debug = migrate(&c, "debug", &[], "app");
    assert!(!debug.contains("false"), "{debug}");
}

#[test]
fn disabled_nodes_are_removed_with_separators_and_semicolons() {
    let c = Case::new();
    project(
        &c.0,
        "app",
        r#"#![no_std]
use soroban_sdk::{contract,contractimpl,contracttype};
#[cfg(test)] mod tests {
    extern "C" {fn foreign();}
    #[cfg(unknown)] trait T {fn example();}
    enum V {A,B}
    struct S {x:u32}
    fn sample<T>(n:u32) {
        let S{x:y}=S{x:1};
        match n {x=>x};
        let _=cfg!(unknown);
    }
}
#[contracttype] pub struct Data {
    #[cfg(test)] ignored:u32 /* unused */ ,
    pub live:u32,
}
#[contract] pub struct App;
#[contractimpl] impl App {
    pub fn value(#[cfg(test)] ignored:u32,n:u32)->u32 {
        #[cfg(test)] let ignored=cfg!(unknown);
        #[cfg(test)] ignored();
        n
    }
}
"#,
    );
    let rt = migrate(&c, "selected", &[], "app");
    assert!(
        !rt.contains("ignored") && !rt.contains("unused") && !rt.contains("unknown"),
        "{rt}"
    );
    compile_unverified(&rt).unwrap();
}

#[test]
fn ambiguous_active_settings_and_invalid_conditions_fail_closed() {
    let c = Case::new();
    for (file, condition, diagnostic) in [
        (
            "Cargo.toml",
            "#[cfg(from_build_script)] mod missing;",
            "Cannot determine cfg predicate from_build_script",
        ),
        (
            "Cargo.toml",
            "#[cfg_attr(flag,allow(unused))] mod missing;",
            "Cannot determine cfg predicate flag",
        ),
        (
            "src/lib.rs",
            "#[cfg(feature=\"optional\")] mod missing;",
            "require a package manifest",
        ),
        (
            "Cargo.toml",
            "#[cfg(not(true,false))] mod missing;",
            "cfg(not(predicate))",
        ),
        (
            "Cargo.toml",
            "#[cfg(true)] #[cfg_attr(true,path=\"other.rs\")] mod missing;",
            "Unsupported production module",
        ),
        ("Cargo.toml", "#![cfg(false)]", "disabled by cfg"),
    ] {
        project(
            &c.0,
            "app",
            &format!(
                "{}\n{condition}",
                if condition.starts_with("#!") {
                    ""
                } else {
                    HELLO
                }
            ),
        );
        let out = run(&c, &[file], false);
        assert!(out.contains(diagnostic), "{condition}: {out}");
    }
    for (open, base, count, diagnostic) in [
        ("not(", "true", 64, "predicate nesting"),
        ("cfg_attr(true,", "allow(unused)", 32, "cfg_attr nesting"),
    ] {
        let nested = format!("{}{base}{}", open.repeat(count), ")".repeat(count));
        let condition = if base == "true" {
            format!("cfg({nested})")
        } else {
            nested
        };
        project(
            &c.0,
            "app",
            &format!("{HELLO}\n#[{condition}] mod missing;"),
        );
        let out = run(&c, &[], false);
        assert!(out.contains(diagnostic), "{out}");
    }
    for (extra, diagnostic) in [
        ("[profile.release]\ndebug-assertions=1", "Expected boolean"),
        (
            "[profile.release.package.'*']\ndebug-assertions=true",
            "Cannot determine cfg(debug_assertions)",
        ),
    ] {
        project(
            &c.0,
            "app",
            &format!("{HELLO}\n#[cfg(debug_assertions)] mod debug;"),
        );
        add(&c.0, extra);
        let out = run(&c, &[], false);
        assert!(out.contains(diagnostic), "{out}");
    }
    assert!(!c.0.join("rattle").exists());
}

const COST: &str = r#"#![no_std]
use soroban_sdk::{contract,contractimpl};
#[cfg(any(feature="enable", feature="force"))] use prices::price;
#[contract] pub struct App;
#[contractimpl] impl App {
    #[cfg(any(feature="enable", feature="force"))]
    pub fn fee()->u32 {price()}
    #[cfg(not(any(feature="enable",feature="force")))]
    pub fn fee()->u32 {0}
}"#;

#[test]
fn workspace_optional_and_weak_dependency_features_follow_enabled_edges() {
    let c = Case::new();
    fs::write(
        c.0.join("Cargo.toml"),
        r#"[workspace]
members=['guest','rates']
[workspace.dependencies]
prices={package='rates',path='rates',default-features=false,features=['shared']}
"#,
    )
    .unwrap();
    let guest = c.0.join("guest");
    project(&guest, "app", COST);
    add(
        &guest,
        r#"prices={workspace=true, optional=true,features=['local']}
[features]
enable=['dep:prices']
fast=['prices?/fast']
force=['prices/fast']"#,
    );
    let rates = c.0.join("rates");
    project(
        &rates,
        "rates",
        r#"
#[cfg(any(not(feature="shared"),not(feature="local"),feature="default"))]
mod bad_defaults;
#[cfg(feature="fast")] pub fn price()->u32{44}
#[cfg(not(feature="fast"))] pub fn price()->u32{55}
"#,
    );
    add(
        &rates,
        "[features]\ndefault=[]\nlocal=[]\nshared=[]\nfast=[]",
    );
    fs::write(rates.join("build.rs"), "compile_error!(\"not executed\");").unwrap();
    for (name, selected, price) in [
        ("weak", "fast", None),
        ("ordinary", "enable", Some(55)),
        ("both", "fast,enable", Some(44)),
        ("strong", "force", Some(44)),
    ] {
        let rt = migrate(&c, name, &["--features", selected], "app");
        assert!(!c.0.join(name).join("rates.rt").exists());
        if let Some(price) = price {
            assert!(rt.contains(&format!("fn price()->u32{{{price}}}")), "{rt}");
        } else {
            assert!(!rt.contains("price"), "{rt}");
        }
        assert!(!rt.contains("bad_defaults"), "{rt}");
        compile_unverified(&rt).unwrap();
    }
    assert!(run(&c, &["--features", "prices"], false).contains("Unknown feature prices"));
}

#[test]
fn implicit_optional_features_and_forwarding_activate_only_local_selections() {
    let c = Case::new();
    let guest = r#"use soroban_sdk::{contract,contractimpl};
    #[contract] pub struct App;
    #[contractimpl] impl App {
        #[cfg(feature="rates")] pub fn fee()->u32 { rates::rate() }
        #[cfg(not(feature="rates"))] pub fn fee()->u32 {0}
    }"#;
    project(&c.0, "app", guest);
    add(
        &c.0,
        "rates={path='rates',optional=true}\nunused={path='missing',optional=true}",
    );
    let rates = c.0.join("rates");
    project(
        &rates,
        "rates",
        r#"
    #[cfg(feature="fast")] pub fn rate()->u32{8}
    #[cfg(not(feature="fast"))] pub fn rate()->u32{9}"#,
    );
    add(&rates, "[features]\nfast=[]");
    let off = migrate(&c, "off", &[], "app");
    let regular = migrate(&c, "regular", &["--features", "rates"], "app");
    let fast = migrate(&c, "fast", &["--features", "rates/fast"], "app");
    assert!(!off.contains("rate") && regular.contains("{9}") && fast.contains("{8}"));
    assert!(run(&c, &["--features", "rates/unknown"], false).contains("Unknown feature unknown"));
}

#[test]
fn normal_dependencies_share_feature_requests_including_late_defaults() {
    let c = Case::new();
    project(
        &c.0,
        "app",
        r#"use soroban_sdk::{contract,contractimpl};
    #[contract] pub struct App;
    #[contractimpl] impl App {
        pub fn left()->u32 { left::rate() }
        pub fn right()->u32 { right::rate() }
    }"#,
    );
    add(&c.0, "left={path='left'}\nright={path='right'}");
    for name in ["left", "right"] {
        let dir = c.0.join(name);
        project(&dir, name, "pub fn rate()->u32 {shared::value()}");
        add(
            &dir,
            &format!(
                "shared={{path='../shared',features=['{name}'],default-features={}}}",
                name == "right"
            ),
        );
    }
    let shared = c.0.join("shared");
    project(
        &shared,
        "shared",
        r#"
    #[cfg(all(feature="left", feature="right",feature="default"))]
    pub fn value()->u32{88}"#,
    );
    add(&shared, "[features]\nleft=[]\nright=[]\ndefault=[]");
    let rt = migrate(&c, "merged", &[], "app");
    assert_eq!(rt.matches("fn value()").count(), 1, "{rt}");
    compile_unverified(&rt).unwrap();
    // Enabling shared.right on the second path introduces the first
    // edge back to left. The completed graph must still be acyclic.
    project(&shared, "shared", "pub fn value()->u32{88}");
    add(
        &shared,
        "left={path='../left',optional=true}\n[features]\nleft=[]\nright=['dep:left']\ndefault=[]",
    );
    let report = run(&c, &[], false);
    assert!(
        report.contains("Cyclic dependency after feature selection"),
        "{report}"
    );
}

#[test]
fn target_tables_and_features_are_merged_only_on_the_guest_platform() {
    let c = Case::new();
    project(&c.0, "demo", HELLO);
    add(
        &c.0,
        r#"
[target.'cfg(unix)'.dependencies]
missing={path='absent',optional=true}
rates={path='missing'}
[target.'cfg (windows)'.dependencies]
rates={path='inactive'}
[target.'x86_64-unknown-linux-gnu'.dependencies]
unused={path='missing'}
[target.'cfg(target_arch = "wasm32")'.dependencies]
rates={path="rates", features=["arch"]}
[target.'cfg(not(unix))'.dependencies]
rates={path="rates",features=["portable"]}
[target.'wasm32v1-none'.dependencies]
rates={path="rates",features=["guest"]}
[target.'cfg(test)'.dev-dependencies]
absent={path="missing"}
"#,
    );
    let rates = c.0.join("rates");
    project(
        &rates,
        "rates",
        r#"#[cfg(all(feature="guest",feature="arch",feature="portable"))]
    pub const VALUE:u32=5;"#,
    );
    add(&rates, "[features]\nguest=[]\nportable=[]\narch=[]");
    let rt = migrate(&c, "chosen", &["--all-features"], "demo");
    assert!(rt.contains("const VALUE:u32=5;"), "{rt}");
    add(
        &c.0,
        "[target.'cfg(target_os=\"none\")'.dependencies]\nrates={path='conflict'}",
    );
    let out = run(&c, &[], false);
    assert!(out.contains("Conflicting active dependency"), "{out}");
}

#[test]
fn invalid_feature_graphs_do_not_accidentally_select_sources() {
    let c = Case::new();
    for (edge, expected) in [
        ("dep:soroban-sdk", "optional dependency"),
        ("unused", "Unknown feature unused"),
        ("bad/fast", "Unknown dependency bad"),
        ("soroban-sdk?/testutils", "Invalid dependency feature"),
        ("soroban-sdk/zero/one", "Invalid dependency feature"),
        ("soroban-sdk/", "Invalid dependency feature"),
    ] {
        project(&c.0, "app", HELLO);
        add(&c.0, &format!("[features]\ndefault=['{edge}']"));
        let report = run(&c, &[], false);
        assert!(report.contains(expected), "{edge} {report}");
    }
    project(&c.0, "app", HELLO);
    add(&c.0, "rates={path='rates',optional='sometimes'}");
    assert!(run(&c, &[], false).contains("Invalid Cargo manifest"));
    project(&c.0, "app", HELLO);
    add(&c.0, "[target.'cfg[unix]'.dependencies]\nfoo='1'");
    assert!(run(&c, &[], false).contains("Invalid target configuration"));
    project(&c.0, "app", HELLO);
    add(&c.0, "helper={workspace=true}");
    assert!(run(&c, &[], false).contains("Select its workspace manifest"));
    project(&c.0, "app", HELLO);
    let path = c.0.join("Cargo.toml");
    let spec = fs::read_to_string(&path)
        .unwrap()
        .replace("'30.1.0'", "{version='30',optional=true}");
    fs::write(path, &spec).unwrap();
    assert!(run(&c, &[], false).contains("active soroban-sdk"));
    assert!(run(&c, &["--dry-run", "--features", "soroban-sdk"], true).contains("Dry run complete"));
    project(&c.0, "app", HELLO);
    add(
        &c.0,
        "[target.'cfg(feature=\"test\")'.dependencies]\nfoo='1'",
    );
    assert!(run(&c, &[], false).contains("require a package manifest"));
    project(&c.0, "app", HELLO);
    add(&c.0,"helper={workspace=true,default-features=false}\n[workspace.dependencies]\nhelper={path='helper'}");
    assert!(run(&c, &[], false).contains("Disable default features"));
    assert!(!c.0.join("rattle").exists());
}

#[test]
fn a_workspace_contract_dependency_cycle_is_not_an_empty_workspace() {
    let c = Case::new();
    fs::write(c.0.join("Cargo.toml"), "[workspace]\nmembers=['a','b']").unwrap();
    for (name, dep) in [("a", "b"), ("b", "a")] {
        let dir = c.0.join(name);
        project(&dir, name, HELLO);
        add(&dir, &format!("{dep}={{path='../{dep}'}}"));
    }
    let out = run(&c, &[], false);
    assert!(out.contains("Cyclic dependency"), "{out}");
}
#[test]
fn pace_migrates_sorting_and_counting_from_the_same_source() {
    let c = Case::new();
    let input = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/pace/rust/Cargo.toml");
    for (selector, sort) in [("--all-features", true), ("--no-default-features", false)] {
        let out = c.0.join(if sort { "sorted" } else { "counted" });
        run(
            &c,
            &[
                input.to_str().unwrap(),
                "--package",
                "laps",
                selector,
                "--out",
                out.to_str().unwrap(),
            ],
            true,
        );
        let source = fs::read_to_string(out.join("laps.rt")).unwrap();
        assert_eq!(source.contains("sort_unstable"), sort);
        assert_eq!(source.contains("below"), !sort);
        assert!(source.contains("NonZeroU32") && source.contains("record"));
        compile_unverified(&source).unwrap();
    }
}
