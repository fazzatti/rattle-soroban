//! Exercise the command-line boundary independently of the Wasm runtime.
#[path = "support/case.rs"]
mod case;

use case::{Case, CLI};
use std::{fs, process::Command};

#[test]
fn help_explains_how_to_request_solver_details() {
    let result = Command::new(CLI).arg("--help").output().unwrap();
    assert!(result.status.success());
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.contains("--verbose"));
    assert!(stdout.contains("Z3 version"));
    assert!(result.stderr.is_empty());
}

#[test]
fn missing_source_names_the_requested_file() {
    let case = Case::new();
    let error = case.run(
        Command::new(CLI).args(["build", "missing.rt"]),
        Some("Cannot read missing.rt"),
    );
    assert!(error.contains("Build failed. No new Wasm written."));
}

#[test]
fn building_a_string_contract_does_not_claim_verification() {
    let case = Case::new();
    let source = include_str!("../../examples/hello-world/hello.rt");
    fs::write(case.0.join("hello.rt"), source).unwrap();
    let result = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "hello.rt", "--unverified"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.contains("Building hello.rt"));
    assert!(stdout.contains("✓ Built out/unverified/hello.wasm"));
    assert!(!stdout.contains("Verified"));
    assert!(!stdout.contains("All functions verified."));
    assert!(case.0.join("out/unverified/hello.wasm").is_file());
}

#[test]
fn verifying_a_saved_module_can_show_solver_details() {
    let case = Case::new();
    case.build(
        "#![dialect(Rust)] #[contract] pub fn id(x: u32) -> u32 ensures { x == result } { x }",
        &["--smt-dir", "proof"],
        None,
    );
    let stdout = case.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm", "--verbose"]),
        None,
    );
    let hash = rattle_soroban::verifier::digest(&fs::read(case.out()).unwrap());
    assert!(stdout.contains(&hash));
    assert!(stdout.contains("Z3 UNSAT"));
    assert!(stdout.contains("1 postcondition, all typed inputs"));
}

#[test]
fn parse_error_shows_the_source_line_and_column() {
    let case = Case::new();
    let source = "#![dialect(Rust)]\n#[contract]\npub fn f() -> u32 {\n    missing\n}";
    let error = case.build(source, &[], Some("Cannot compile test.rt"));
    assert!(
        error.contains("Line 4, column 5   unknown local: missing"),
        "{error}"
    );
    assert!(error.contains("        missing\n        ^"), "{error}");
    assert!(!case.out().exists());
}
