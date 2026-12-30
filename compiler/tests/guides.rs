//! Check the contracts and verification transcripts readers can try in the guides.
#[path = "support/case.rs"]
mod case;
use case::{Case, CLI};
use std::{fs, process::Command};

fn transcript(guide: &'static str, marker: &str) -> &'static str {
    guide
        .split("```text\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap().trim_end())
        .find(|block| block.contains(marker))
        .expect("missing verification transcript")
}

fn example(method: &str) -> &'static str {
    include_str!("../soroban.md")
        .split("```rust\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap())
        .find(|source| source.contains(method))
        .unwrap()
}

#[test]
fn the_approval_reader_proves_the_borrowed_deadline_and_exact_error_projection() {
    let c = Case::new();
    c.build(
        example("pub fn deadline(owner:"),
        &["--smt-dir", "proof"],
        None,
    );
    for name in ["deadline", "tagged"] {
        let text = fs::read_to_string(c.0.join(format!("proof/{name}.smt2"))).unwrap();
        assert!(text.starts_with(&format!("; {name} counterexample, wasm sha256 ")));
        assert!(text.ends_with("(check-sat)\n"));
    }
}

#[test]
fn the_alias_example_resolves_the_sdk_path_and_checks_the_price() {
    let c = Case::new();
    c.build(example("pub fn cents()"), &["--smt-dir", "proof"], None);
    assert!(c.out().is_file());
    assert!(c.0.join("proof/cents.smt2").is_file());
}

#[test]
fn the_membership_excerpt_builds_as_a_complete_file() {
    let c = Case::new();
    c.build(example("fn active("), &["--smt-dir", "proof"], None);
    assert!(c.out().is_file());
    assert!(c.0.join("proof/active.smt2").is_file());
}

#[test]
fn a_borrowed_prefix_retains_its_length_across_a_private_call() {
    let c = Case::new();
    c.build(example("fn byte_prefix("), &["--smt-dir", "proof"], None);
    assert!(c.out().is_file());
    assert!(c.0.join("proof/byte_prefix.smt2").is_file());
}

#[test]
fn the_implementation_guide_proves_the_public_quote() {
    let c = Case::new();
    c.build(example("fn quote("), &["--smt-dir", "proof"], None);
    assert!(c.out().is_file());
    assert!(c.0.join("proof/quote.smt2").is_file());
}

#[test]
fn the_guide_client_preserves_the_vault_target_and_amount() {
    let c = Case::new();
    let source = example("fn preview(");
    c.build(source, &["--smt-dir", "proof"], None);
    let spec = fs::read_to_string(c.0.join("proof/spec.json")).unwrap();
    assert!(spec.contains("Vault::preview_deposit(vault, assets)"));
}

#[test]
fn the_attendance_guide_proves_entry_and_arbitrary_item_with_one_report() {
    let c = Case::new();
    let output = c.build(example("fn record("), &["--smt-dir", "proof"], None);
    assert_eq!(output.matches("record").count(), 1, "{output}");
    assert!(c.0.join("proof/record.smt2").is_file());
    assert!(c.0.join("proof/record.item.smt2").is_file());
}

#[test]
fn both_methods_in_the_reusable_conditions_guide_verify() {
    let c = Case::new();
    let output = c.build(example("conditions bounded("), &[], None);
    assert_eq!(output.matches("✓ L").count(), 10, "{output}");
    assert!(
        output.contains("double")
            && output.contains("bonus")
            && output.contains("bounded(balance, MAX_POINTS)")
            && output.contains("bounded(amount, 100)"),
        "{output}"
    );
}

#[test]
fn changing_the_bonus_body_breaks_the_guides_local_rule() {
    let c = Case::new();
    let source =
        example("conditions bounded(").replace("        amount + 10\n", "        amount + 5\n");
    fs::write(c.0.join("rewards.rt"), source).unwrap();
    let rejection = c.run(
        Command::new(CLI).args(["verify", "rewards.rt", "--function", "bonus"]),
        Some("✗ bonus"),
    );
    let excerpt = transcript(
        include_str!("../soroban.md"),
        "bounded(amount, 100) applied",
    );
    assert!(rejection.contains(excerpt), "{rejection}");
    assert!(!c.0.join("out").exists());
}

#[test]
fn the_counter_guide_reports_the_applied_key_and_the_original_rule_lines() {
    let c = Case::new();
    let counter = include_str!("../../examples/verified-counter/counter.rt");
    fs::write(c.0.join("counter.rt"), counter).unwrap();
    let result = Command::new(CLI)
        .current_dir(&c.0)
        .args(["verify", "counter.rt", "--function", "get"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let log = String::from_utf8(result.stdout).unwrap();
    let excerpt = transcript(
        include_str!("../../examples/verified-counter/README.md"),
        "read_count(COUNT) applied",
    );
    assert!(log.contains(excerpt), "{log}");
}

#[test]
fn the_compiler_guide_matches_the_complete_increment_report() {
    let c = Case::new();
    let counter = include_str!("../../examples/verified-counter/counter.rt");
    fs::write(c.0.join("counter.rt"), counter).unwrap();
    let result = Command::new(CLI)
        .current_dir(&c.0)
        .args(["verify", "counter.rt", "--function", "increment"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let log = String::from_utf8(result.stdout).unwrap();
    assert_eq!(
        log.trim_end(),
        transcript(
            include_str!("../README.md"),
            "Verifying increment in counter.rt"
        )
    );
}

// Rust implements the compiler, editor and tests. SDK syntax in strings is
// compiler input, so inspect actual attributes instead of matching text.
#[test]
fn rust_sources_do_not_declare_soroban_contracts() {
    use syn::visit::Visit;
    #[derive(Default)]
    struct Declarations(Vec<usize>);
    impl<'ast> Visit<'ast> for Declarations {
        fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
            if let Some(segment) = attr.path().segments.last() {
                let name = &segment.ident;
                if name == "contract" || name == "contractimpl" {
                    self.0.push(name.span().start().line);
                }
            }
        }
    }
    let mut unexpected = Vec::new();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let output = Command::new("git")
        .current_dir(root)
        .args(["ls-files", "-co", "--exclude-standard", "-z", "--", "*.rs"])
        .output()
        .unwrap();
    assert!(output.status.success() && !output.stdout.is_empty());
    for file in std::str::from_utf8(&output.stdout)
        .unwrap()
        .split_terminator('\0')
    {
        let path = root.join(file);
        if !path.is_file() {
            continue;
        }
        let code = fs::read_to_string(path).unwrap();
        if code.contains("contract") {
            let syntax = syn::parse_file(&code).unwrap_or_else(|err| panic!("{file}: {err}"));
            let mut declarations = Declarations::default();
            declarations.visit_file(&syntax);
            for line in declarations.0 {
                unexpected.push(format!("{file}:{line}"));
            }
        }
    }
    assert!(
        unexpected.is_empty(),
        "Unexpected SDK declarations in {unexpected:?}"
    );
}
