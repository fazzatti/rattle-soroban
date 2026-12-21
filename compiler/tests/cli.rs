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
fn a_failed_effect_shows_only_the_rule_and_example_even_after_a_valid_constructor() {
    let case = Case::new();
    fs::write(
        case.0.join("missing-auth.rt"),
        include_str!("../../examples/verification-failures/missing-auth.rt"),
    )
    .unwrap();
    let result = Command::new(CLI)
        .current_dir(&case.0)
        .env("NO_COLOR", "1")
        .args(["build", "missing-auth.rt"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        "Verifying missing-auth.rt\n\n"
    );
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.contains("✗ reset"), "{error}");
    assert!(
        error.contains("Line 22   requires_auth { instance[OWNER].unwrap() }"),
        "{error}"
    );
    assert_eq!(error.matches("Verification failed").count(), 1);
    assert_eq!(error.matches("Counterexample").count(), 1);
    assert!(!error.contains("Rattle"));
    assert!(!error.contains("Z3"));
    assert!(!error.contains("✓"));
}

#[test]
fn a_numeric_failure_has_one_counterexample_and_no_prover_diagnostics() {
    let case = Case::new();
    fs::write(
        case.0.join("wrong.rt"),
        include_str!("../../examples/verification-failures/wrong-increment.rt"),
    )
    .unwrap();
    let result = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "wrong.rt"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        "Verifying wrong.rt\n\n"
    );
    let error = String::from_utf8(result.stderr).unwrap();
    assert_eq!(error.matches("Verification failed").count(), 1);
    assert_eq!(error.matches("Counterexample").count(), 1);
    assert!(error.contains("Expected result  1"), "{error}");
    assert!(error.contains("Actual result    2"), "{error}");
    assert!(!error.contains("Rattle"));
    assert!(!error.contains("has goals"));
    assert!(!error.contains("Z3"));
}

#[test]
fn verbose_effect_failure_exposes_both_checks_for_debugging() {
    let case = Case::new();
    fs::write(
        case.0.join("event.rt"),
        include_str!("../../examples/verification-failures/wrong-event.rt"),
    )
    .unwrap();
    let result = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "event.rt", "--verbose"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.contains("Rattle / AnTT"), "{stdout}");
    assert!(stdout.contains("Canonical Wasm"), "{stdout}");
    assert!(stdout.contains("Z3"), "{stdout}");
    assert!(!stdout.contains("All functions verified."));
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.contains("emits { Saved(result) }"), "{error}");
    assert_eq!(error.matches("Counterexample").count(), 1);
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

#[test]
fn successful_checks_and_builds_are_green() {
    let case = Case::new();
    fs::write(
        case.0.join("id.rt"),
        "#![dialect(Rust)] #[contract] pub fn id(x: u32) -> u32 ensures { result == x } { x }",
    )
    .unwrap();
    let output = case.run(
        Command::new(CLI)
            .env_remove("NO_COLOR")
            .env("CLICOLOR_FORCE", "1")
            .args(["build", "id.rt"]),
        None,
    );
    assert!(output.contains("\x1b[1;32m  ✓ id                    Verified\x1b[0m"));
    assert!(output.contains("\x1b[1;32mAll functions verified.\x1b[0m"));
    assert!(output.contains("\x1b[1;32m  ✓ Built out/id.wasm"));
    assert!(output.ends_with("bytes)\x1b[0m\n"));
}

#[test]
fn a_failed_proof_colors_the_error_and_leaves_the_witness_plain() {
    let case = Case::new();
    fs::write(
        case.0.join("wrong-increment.rt"),
        include_str!("../../examples/verification-failures/wrong-increment.rt"),
    )
    .unwrap();
    let error = case.run(
        Command::new(CLI)
            .env_remove("NO_COLOR")
            .env("CLICOLOR_FORCE", "1")
            .args(["build", "wrong-increment.rt"]),
        Some("Verification failed"),
    );
    assert!(error.starts_with("\x1b[1;31m  ✗ increment             Verification failed\x1b[0m\n"));
    assert!(error.contains("Expected result  1\n      Actual result    2"));
    assert!(error.ends_with("\x1b[1;31mBuild failed. No new Wasm written.\x1b[0m\n"));
    assert_eq!(error.matches("\x1b[").count(), 4);
}

#[test]
fn skipping_verification_shows_a_yellow_warning() {
    let case = Case::new();
    fs::write(
        case.0.join("hello.rt"),
        include_str!("../../examples/hello-world/hello.rt"),
    )
    .unwrap();
    let result = Command::new(CLI)
        .current_dir(&case.0)
        .env_remove("NO_COLOR")
        .env("CLICOLOR_FORCE", "1")
        .args(["build", "hello.rt", "--unverified"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.contains("\x1b[1;33m  ! Verification skipped (--unverified).\x1b[0m"));
    assert!(!stdout.contains("All functions verified."));
}

#[test]
fn redirected_reports_default_to_plain_text() {
    let case = Case::new();
    fs::write(
        case.0.join("bad.rt"),
        "#![dialect(Rust)] #[contract] pub fn id(x: u32) -> u32 ensures { result > x } { x }",
    )
    .unwrap();
    let result = Command::new(CLI)
        .current_dir(&case.0)
        .env_remove("NO_COLOR")
        .env_remove("CLICOLOR_FORCE")
        .env("TERM", "xterm-256color")
        .args(["build", "bad.rt"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Verification failed"));
    assert!(!result.stdout.contains(&0x1b));
    assert!(!result.stderr.contains(&0x1b));
}

#[test]
fn no_color_overrides_forced_color_on_errors() {
    let case = Case::new();
    let error = case.run(
        Command::new(CLI)
            .env("NO_COLOR", "1")
            .env("CLICOLOR_FORCE", "1")
            .args(["build", "missing.rt"]),
        Some("Cannot read missing.rt"),
    );
    assert!(!error.contains('\x1b'));
}

#[test]
fn a_constant_without_inputs_has_one_symbolic_path() {
    let c = case::Case::new();
    let source = r#"#![dialect(Rust)]
#[contract] pub fn fixed()->u32 ensures {result==7} {7}"#;
    let compiled = rattle_soroban::compile(source, true).unwrap();
    std::fs::write(c.0.join("fixed.wasm"), compiled.wasm).unwrap();
    std::fs::write(
        c.0.join("claims.json"),
        serde_json::to_vec(&compiled.checks.unwrap().contracts).unwrap(),
    )
    .unwrap();
    let log = c.run(
        std::process::Command::new(case::CLI).args([
            "verify",
            "claims.json",
            "fixed.wasm",
            "--verbose",
        ]),
        None,
    );
    assert!(log.contains("1 symbolic path, 1 postcondition"), "{log}");
}
