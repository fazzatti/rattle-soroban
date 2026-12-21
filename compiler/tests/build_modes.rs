//! The same source must reach code generation in both modes. Only the default
//! build may report a proof or publish to the default verified location.
#[path = "support/case.rs"]
mod case;

use case::{Case, CLI};
use std::{fs, process::Command};

const WRONG_INCREMENT: &str =
    include_str!("../../examples/verification-failures/wrong-increment.rt");
const MISSING_AUTH: &str = include_str!("../../examples/verification-failures/missing-auth.rt");
const MISSING_MODIFIES: &str =
    include_str!("../../examples/verification-failures/missing-modifies.rt");
const WRONG_EVENT: &str = include_str!("../../examples/verification-failures/wrong-event.rt");
const WRONG_TOTAL: &str = include_str!("../../examples/verification-failures/wrong-total.rt");

#[test]
fn a_pure_function_reports_its_arguments_without_storage_rows() {
    let case = Case::new();
    let error = case.build(WRONG_TOTAL, &[], Some("✗ total"));
    assert!(
        error.contains("ensures { result == price + fee }"),
        "{error}"
    );
    assert!(error.contains("Argument price"), "{error}");
    assert!(error.contains("Argument fee"), "{error}");
    assert!(error.contains("Expected result"), "{error}");
    assert!(error.contains("Actual result"), "{error}");
    assert!(!error.contains("Initial "), "{error}");
    assert!(!error.contains("Final "), "{error}");
    assert!(!error.contains("Writes"), "{error}");
    assert!(!case.out().exists());
}

#[test]
fn the_unverified_build_accepts_a_total_that_omits_the_fee() {
    let case = Case::new();
    fs::write(case.0.join("total.rt"), WRONG_TOTAL).unwrap();
    let output = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "total.rt", "--unverified"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wasm = fs::read(case.0.join("out/unverified/total.wasm")).unwrap();
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
}

#[test]
fn the_default_build_catches_the_wrong_increment() {
    let case = Case::new();
    let error = case.build(WRONG_INCREMENT, &[], Some("✗ increment"));
    assert!(error.contains("Expected result  1"), "{error}");
    assert!(error.contains("Actual result    2"), "{error}");
    assert!(!case.out().exists());
}

#[test]
fn the_unverified_increment_is_written_separately_and_labeled() {
    let case = Case::new();
    fs::write(case.0.join("test.rt"), WRONG_INCREMENT).unwrap();
    let output = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "test.rt", "--unverified"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary = String::from_utf8(output.stdout).unwrap();
    assert!(
        summary.contains("Verification skipped (--unverified)"),
        "{summary}"
    );
    assert!(!summary.contains("Verified"));
    assert!(!summary.contains("All functions verified."));
    assert!(!case.out().exists());
    let wasm = fs::read(case.0.join("out/unverified/test.wasm")).unwrap();
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
}

#[test]
fn the_default_build_requires_the_owner_check() {
    let case = Case::new();
    let error = case.build(
        MISSING_AUTH,
        &[],
        Some("requires_auth { instance[OWNER].unwrap() }"),
    );
    assert!(
        error.contains(
            "Call require_auth() on the expected address before any write, event or external call."
        ),
        "{error}"
    );
    assert!(error.contains("Auth calls     0"), "{error}");
    assert!(!case.out().exists());
}

#[test]
fn the_unverified_build_accepts_missing_auth_and_respects_an_explicit_path() {
    let case = Case::new();
    fs::write(case.0.join("reset.rt"), MISSING_AUTH).unwrap();
    let output = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "--unverified", "reset.rt", "-o", "demo.wasm"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wasm = fs::read(case.0.join("demo.wasm")).unwrap();
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
    assert!(!case.0.join("out").exists());
}

#[test]
fn an_ensures_clause_does_not_authorize_a_storage_write() {
    let case = Case::new();
    let error = case.build(MISSING_MODIFIES, &[], Some("Unexpected write to 'count'"));
    assert!(error.contains("modifies { instance[COUNT] }"), "{error}");
    assert!(!case.out().exists());
}

#[test]
fn the_unverified_build_accepts_an_undeclared_write() {
    let case = Case::new();
    fs::write(case.0.join("save.rt"), MISSING_MODIFIES).unwrap();
    let output = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "save.rt", "--unverified"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wasm = fs::read(case.0.join("out/unverified/save.wasm")).unwrap();
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
}

#[test]
fn the_default_build_checks_the_event_payload() {
    let case = Case::new();
    let error = case.build(WRONG_EVENT, &[], Some("emits { Saved(result) }"));
    assert!(
        error.contains("The event must carry the returned value."),
        "{error}"
    );
    assert!(error.contains("Event Saved"), "{error}");
    assert!(!case.out().exists());
}

#[test]
fn the_unverified_build_accepts_the_wrong_event_payload() {
    let case = Case::new();
    fs::write(case.0.join("event.rt"), WRONG_EVENT).unwrap();
    let output = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "event.rt", "--unverified"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wasm = fs::read(case.0.join("out/unverified/event.wasm")).unwrap();
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
}

#[test]
fn an_unverified_build_preserves_an_existing_verified_module_and_its_proofs() {
    let case = Case::new();
    let correct = WRONG_INCREMENT.replace("let next = count + 2;", "let next = count + 1;");
    case.build(&correct, &["--smt-dir", "proof"], None);
    let original = fs::read(case.out()).unwrap();
    let query = fs::read(case.0.join("proof/increment.smt2")).unwrap();
    fs::write(case.0.join("test.rt"), WRONG_INCREMENT).unwrap();
    let output = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "test.rt", "--unverified"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_ne!(
        fs::read(case.0.join("out/unverified/test.wasm")).unwrap(),
        original
    );
    assert_eq!(fs::read(case.out()).unwrap(), original);
    assert_eq!(
        fs::read(case.0.join("proof/increment.smt2")).unwrap(),
        query
    );
    case.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/unverified/test.wasm"]),
        Some("Wasm differs from the canonical module for this specification"),
    );
}

#[test]
fn skipping_verification_preserves_executable_authorization_and_events() {
    let case = Case::new();
    let source = include_str!("../../examples/verified-counter/counter.rt");
    case.build(source, &[], None);
    let output = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "test.rt", "--unverified", "--verbose"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("Z3"), "{text}");
    assert_eq!(
        fs::read(case.0.join("out/unverified/test.wasm")).unwrap(),
        fs::read(case.out()).unwrap()
    );
}

#[test]
fn unannotated_functions_cannot_silently_bypass_default_verification() {
    let case = Case::new();
    case.build(
        "#![dialect(Rust)] #[contract] pub fn f() -> u32 { 1 }",
        &[],
        Some("missing ensures"),
    );
    assert!(!case.out().exists());
}

#[test]
fn opting_out_does_not_disable_syntax_checks() {
    let case = Case::new();
    case.build(
        "#![dialect(Rust)] #[contract] pub fn f() -> u32 { unknown }",
        &["--unverified"],
        Some("unknown local"),
    );
    assert!(!case.0.join("out").exists());
}

#[test]
fn unverified_builds_cannot_export_proofs() {
    let case = Case::new();
    case.build(
        WRONG_INCREMENT,
        &["--unverified", "--smt-dir", "proof"],
        Some("Cannot use --smt-dir with --unverified"),
    );
    assert!(!case.0.join("proof").exists());
    assert!(!case.0.join("out").exists());
}

#[test]
fn conflicting_verification_flags_are_rejected() {
    let case = Case::new();
    case.build(
        WRONG_INCREMENT,
        &["--verify", "--unverified"],
        Some("Choose just one verification mode"),
    );
    assert!(!case.0.join("out").exists());
}

#[test]
fn the_default_build_rejects_an_extra_storage_read_even_if_the_result_is_correct() {
    let case = Case::new();
    let source = include_str!("../../examples/verification-failures/extra-read.rt");
    let error = case.build(source, &[], Some("Unexpected read of 'bonus'"));
    assert!(error.contains("reads { instance[COUNT] }"), "{error}");
    assert!(!case.out().exists());
}

#[test]
fn the_unverified_build_accepts_the_extra_storage_read() {
    let case = Case::new();
    let source = include_str!("../../examples/verification-failures/extra-read.rt");
    fs::write(case.0.join("get.rt"), source).unwrap();
    let output = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "get.rt", "--unverified"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wasm = fs::read(case.0.join("out/unverified/get.wasm")).unwrap();
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
}
