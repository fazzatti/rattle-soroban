//! Keep the standalone contracts in the language guide executable.
#[path = "support/case.rs"]
mod case;
use case::Case;
use std::fs;

fn example(method: &str) -> &'static str {
    include_str!("../soroban.md")
        .split("```rust\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap())
        .find(|source| source.contains(method))
        .unwrap()
}

#[test]
fn the_membership_excerpt_builds_as_a_complete_file() {
    let c = Case::new();
    c.build(example("fn active("), &["--smt-dir", "proof"], None);
    assert!(c.out().is_file());
    assert!(c.0.join("proof/active.smt2").is_file());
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
