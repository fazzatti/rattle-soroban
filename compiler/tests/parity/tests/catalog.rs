//! Derive the denominator from the SDK resolved by the reference contracts.
//! This is a deliberately pinned inventory, not a general cfg evaluator.
use super::artifacts;
#[path = "../../host/annotations.rs"]
mod annotations;
mod migrated_source;
mod mir;
mod public;
mod sdk_surface;
use std::{collections::BTreeSet, fs, path::PathBuf, process::Command};
use syn::{ext::IdentExt, Attribute, ImplItem, Item, Meta, Type, Visibility};

fn sdk() -> PathBuf {
    let metadata = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version=1",
            "--locked",
            "--offline",
            "--filter-platform",
            "wasm32v1-none",
            "--manifest-path",
            "../parity/Cargo.toml",
        ])
        .output()
        .unwrap();
    assert!(
        metadata.status.success(),
        "{}",
        String::from_utf8_lossy(&metadata.stderr)
    );
    let graph: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
    let package = graph["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "soroban-sdk")
        .unwrap();
    assert_eq!(
        package["version"],
        rattle_soroban::SDK_COMPATIBILITY_VERSION,
        "review the inventory when upgrading"
    );
    // Source cfgs and the documentation below must describe the exact
    // feature union compiled by the guest workspace.
    let resolved = graph["resolve"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == package["id"])
        .unwrap();
    assert_eq!(
        resolved["features"],
        serde_json::json!(["alloc", "hazmat", "hazmat-address", "hazmat-crypto"]),
        "review the SDK guest features"
    );
    PathBuf::from(package["manifest_path"].as_str().unwrap()).with_file_name("src")
}

fn supported_target(attrs: &[Attribute]) -> bool {
    !attrs.iter().any(|a| {
        if a.path().is_ident("deprecated") {
            return true;
        }
        let Meta::List(l) = &a.meta else { return false };
        if l.path.is_ident("doc") {
            return l.tokens.to_string() == "hidden";
        }
        if !l.path.is_ident("cfg") {
            return false;
        }
        let condition = l.tokens.to_string().replace(' ', "");
        match condition.as_str() {
            "target_family=\"wasm\""
            | "feature=\"alloc\""
            | "any(test,feature=\"hazmat-address\")" => false,
            "test" | "any(test,feature=\"testutils\")" | "not(target_family=\"wasm\")" => true,
            _ => panic!("review SDK cfg {condition}"),
        }
    })
}

fn inventory() -> BTreeSet<String> {
    let src = sdk();
    let mut methods = BTreeSet::new();
    // Include the optional payload and raw host adapters. The two public
    // curve submodules are in crypto/. crypto/utils.rs is private.
    let mut files = fs::read_dir(&src)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "rs"))
        .collect::<Vec<_>>();
    files.extend([src.join("crypto/bls12_381.rs"), src.join("crypto/bn254.rs")]);
    for file in files {
        let text = fs::read_to_string(file).unwrap();
        let unit = syn::parse_file(&text).unwrap();
        if !supported_target(&unit.attrs) {
            continue;
        }
        for item in unit.items {
            if let Item::Macro(m) = &item {
                // Both SDK macros generate inherent methods. Tie the list
                // to the actual invocations, including any new wrapper.
                let generated: &[&str] = if m.mac.path.is_ident("impl_num_wrapping_val_type") {
                    &["env", "as_val", "to_val", "to_val_type"]
                } else if m.mac.path.is_ident("impl_bytesn_repr") {
                    &[
                        "into_bytes",
                        "to_bytes",
                        "as_bytes",
                        "to_array",
                        "from_array",
                        "as_val",
                        "to_val",
                    ]
                } else {
                    continue;
                };
                let ty = m.mac.tokens.clone().into_iter().next().unwrap();
                for method in generated {
                    methods.insert(format!("{ty}.{method}"));
                }
            }
            let Item::Impl(block) = item else { continue };
            if block.trait_.is_some() {
                continue;
            }
            let Type::Path(t) = *block.self_ty else {
                continue;
            };
            let ty = t.path.segments.last().unwrap().ident.to_string();
            if matches!(ty.as_str(), "MaybeEnv" | "EnvTestState") || !supported_target(&block.attrs)
            {
                continue;
            }
            for item in block.items {
                if let ImplItem::Fn(f) = item {
                    // The SDK promotes Env::crypto_hazmat from pub(crate)
                    // using the visibility attribute on the actual method.
                    let exposed=f.attrs.iter().any(|a|matches!(&a.meta,Meta::List(l)
                        if l.path.is_ident("cfg_attr")&&l.tokens.to_string().replace(' ',"")=="any(test,feature=\"hazmat-crypto\"),visibility::make(pub)"));
                    if (matches!(f.vis, Visibility::Public(_)) || exposed)
                        && supported_target(&f.attrs)
                    {
                        methods.insert(format!("{ty}.{}", f.sig.ident));
                    }
                }
            }
        }
    }
    methods
}

#[test]
fn typed_witnesses_match() {
    check_methods(None);
}

#[test]
fn every_core_sdk_method_is_accounted_for() {
    let report = std::env::var_os("RATTLE_PARITY_REPORT").map(PathBuf::from);
    check_methods(report.as_deref());
    check_pairs(report.as_deref());
    if let Some(dir) = report {
        super::metrics::report(&dir);
    }
}

fn sdk_rows() -> impl Iterator<Item = &'static str> {
    include_str!("../catalog.txt")
        .lines()
        .chain(include_str!("../generated.txt").lines())
        .chain(public::LEGACY.lines())
}

fn check_methods(report: Option<&std::path::Path>) {
    let names = inventory().into_iter().collect::<Vec<_>>().join("\n") + "\n";
    if report.is_some() {
        fs::write(artifacts().join("catalog.txt"), &names).unwrap();
    }
    let core = include_str!("../catalog.txt");
    let expected: Vec<_> = core
        .lines()
        .map(|line| line.split_once('\t').unwrap().0)
        .collect();
    assert_eq!(names.lines().collect::<Vec<_>>(), expected);
    let mut witnesses = std::collections::BTreeMap::new();
    let mut bodies = std::collections::BTreeMap::new();
    let mut receivers = std::collections::BTreeMap::new();
    let mir_dir = std::env::var_os("RATTLE_PARITY_MIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| artifacts().join("mir"));
    const RUST: &str = include_str!("../core.tsv");
    const ALLOC: &str = include_str!("../alloc.tsv");
    let mut rust = std::collections::BTreeMap::new();
    for (line, is_rust, is_alloc) in sdk_rows()
        .map(|l| (l, false, false))
        .chain(RUST.lines().map(|l| (l, true, false)))
        .chain(ALLOC.lines().map(|l| (l, true, true)))
    {
        let (method, example) = line.split_once('\t').unwrap();
        let entries = if is_rust { &mut rust } else { &mut witnesses };
        assert!(
            entries.insert(method, example).is_none(),
            "duplicate method {method}"
        );
        let (pair, entry) = example.split_once('.').unwrap();
        for file in ["lib.rs", "contract.rt"] {
            let calls = bodies
                .entry((pair, file))
                .or_insert_with(|| exported_calls(pair, file));
            let body = calls
                .get(entry)
                .unwrap_or_else(|| panic!("missing {example} in {file}"));
            let (_, name) = method.split_once('.').unwrap();
            assert!(
                body.contains(name),
                "{method} missing from {example} in {file}"
            );
        }
        if report.is_some() || std::env::var_os("RATTLE_PARITY_MIR").is_some() {
            let typed = receivers
                .entry(pair)
                .or_insert_with(|| mir::read(&mir_dir, pair));
            let key = if is_alloc && (method.starts_with("str.") || method.starts_with("slice.")) {
                format!("alloc::{method}")
            } else if is_alloc
                && matches!(
                    method.split_once('.').unwrap().0,
                    "Entry" | "OccupiedEntry" | "VacantEntry"
                )
            {
                format!("alloc::collections::btree_map::{method}")
            } else if is_alloc && method.starts_with("PeekMut.") {
                format!("alloc::collections::binary_heap::{method}")
            } else if is_alloc && method.starts_with("Vec.") {
                format!("alloc::vec::{method}")
            } else if is_alloc && method.starts_with("String.") {
                format!("alloc::string::{method}")
            } else {
                method.to_owned()
            };
            assert!(
                typed.get(entry).is_some_and(|calls| calls.contains(&key)),
                "Rust did not resolve {method} in {example}. Review the emitted MIR and pinned SDK."
            );
        }
        if let Some(dir) = report {
            assert!(
                dir.join(example).is_file(),
                "{method} had no successful comparison in {example}"
            );
        }
    }
    assert_eq!(expected.len(), 449, "review the core SDK inventory");
    if report.is_some() {
        println!("Core SDK methods with typed and runtime witnesses: 449/449");
        fs::write(artifacts().join("core.tsv"), RUST).unwrap();
        println!(
            "Rust core methods with typed and runtime witnesses: {}",
            RUST.lines().count()
        );
    }
    if report.is_some() {
        fs::write(artifacts().join("alloc.tsv"), ALLOC).unwrap();
        println!(
            "Rust alloc methods with typed and runtime witnesses: {}",
            ALLOC.lines().count()
        );
    }
    public::check(&witnesses, report.is_some());
    sdk_surface::check(report, &witnesses);
}

// Verify that the named entry point actually calls the mapped operation on
// both sides. This checks the source witnesses in addition to the runtime log.
fn exported_calls(pair: &str, file: &str) -> std::collections::BTreeMap<String, BTreeSet<String>> {
    use syn::visit::{self, Visit};

    #[derive(Default)]
    struct Calls(BTreeSet<String>);
    impl<'a> Visit<'a> for Calls {
        fn visit_expr_method_call(&mut self, call: &'a syn::ExprMethodCall) {
            self.0.insert(call.method.to_string());
            visit::visit_expr_method_call(self, call);
        }
        fn visit_expr_call(&mut self, call: &'a syn::ExprCall) {
            if let syn::Expr::Path(f) = &*call.func {
                self.0
                    .insert(f.path.segments.last().unwrap().ident.to_string());
            }
            visit::visit_expr_call(self, call);
        }
    }
    let text = fs::read_to_string(format!("../parity/{pair}/{file}")).unwrap();
    let syntax = if file.ends_with(".rt") {
        annotations::strip(text)
    } else {
        text
    };
    let mut result = std::collections::BTreeMap::new();
    for item in syn::parse_file(&syntax).unwrap().items {
        if let Item::Impl(block) = item {
            for item in block.items {
                if let ImplItem::Fn(f) = item {
                    let mut calls = Calls::default();
                    calls.visit_block(&f.block);
                    result.insert(f.sig.ident.unraw().to_string(), calls.0);
                }
            }
        }
    }
    result
}

fn pairs() -> impl Iterator<Item = PathBuf> {
    fs::read_dir("../parity")
        .unwrap()
        .map(|d| d.unwrap().path())
        .filter(|path| path.join("contract.rt").is_file())
}

// Fail early on accidental edits to just one copy. The second pass checks
// the actual migrated inputs with the same assertion.
#[test]
fn executable_sources_match() {
    for path in pairs() {
        let pair = path.file_name().unwrap().to_str().unwrap();
        let reference = fs::read_to_string(path.join("lib.rs")).unwrap();
        let reference = reference.strip_prefix("#![no_std]").unwrap();
        // Migration expands both file macros. Compare with the same
        // declarations and embedded bytes from the original source.
        let expanded;
        let reference = if artifacts().join("source").is_dir() {
            expanded = migrated_source::without_lints(
                rattle_soroban::embed_contract_files(reference.to_owned(), &path, &path)
                    .unwrap()
                    .0,
            );
            &expanded
        } else {
            reference
        };
        let input = if artifacts().join("source").is_dir() {
            artifacts().join(format!("source/reference-{pair}.rt"))
        } else {
            path.join("contract.rt")
        };
        let candidate = annotations::strip(fs::read_to_string(input).unwrap());
        let normalize = |s: &str| prettyplease::unparse(&syn::parse_file(s).unwrap());
        assert_eq!(
            normalize(&candidate),
            normalize(reference),
            "{pair} source drift"
        );
    }
}

fn check_pairs(report: Option<&std::path::Path>) {
    let mut inventory = super::metrics::Inventory::default();
    for path in pairs() {
        let pair = path.file_name().unwrap().to_str().unwrap();
        inventory.reference(pair);
    }
    super::apps::check_exports(&mut inventory);
    if let Some(dir) = report {
        inventory.report(dir);
    }
}
