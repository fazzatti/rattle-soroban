//! Exercise a broken local installation in isolated directories. Failing
//! subprocesses never supply a theorem or write a pretend optimized module.
#[path = "support/case.rs"]
mod case;
use case::{Case, CLI};
use rattle_soroban::{compile, report::Report, verifier::verify_with_report};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn price(n:u32)->u32
    requires { n < u32::MAX }
    ensures { result == n+1 }
{ n+1 }"#;
const LEGACY: &str = r#"#![dialect(Rust)]
#[contract] pub fn value()->u32 ensures {result==3} {3}"#;

fn executable(file: &Path, body: &str) {
    fs::write(file, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

fn isolated(c: &Case, source: &str) -> Command {
    fs::create_dir(c.0.join("bin")).unwrap();
    fs::create_dir(c.0.join("prover")).unwrap();
    fs::write(c.0.join("prover/theorem.args"), "--threads\n1\n").unwrap();
    fs::write(c.0.join("test.rt"), source).unwrap();
    let file = c.0.join("bin/rattle-soroban");
    fs::copy(CLI, &file).unwrap();
    let mut cmd = Command::new(file);
    cmd.env("PATH", &c.0).args(["build", "test.rt"]);
    cmd
}

fn broken(c: &Case, script: &str) -> Command {
    let cmd = isolated(c, SOURCE);
    let guest = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "elfuse"
    } else {
        "rattle"
    };
    executable(&c.0.join("prover").join(guest), script);
    cmd
}

#[test]
fn unknown_subcommands_print_usage() {
    let c = Case::new();
    c.run(
        Command::new(CLI).arg("publish"),
        Some("rattle-soroban build"),
    );
}

#[test]
fn client_requires_a_single_name_argument() {
    let c = Case::new();
    c.run(
        Command::new(CLI).args(["client", "x.wasm", "--name"]),
        Some("No client written"),
    );
}

#[test]
fn a_missing_client_interface_names_the_input() {
    let c = Case::new();
    c.run(
        Command::new(CLI).args(["client", "input.wasm"]),
        Some("Cannot read input.wasm"),
    );
}

#[test]
fn verify_rejects_unknown_flags() {
    let c = Case::new();
    c.run(
        Command::new(CLI).args(["verify", "spec", "wasm", "--unverified"]),
        Some("rattle-soroban verify"),
    );
}

#[test]
fn missing_specifications_show_the_actual_path() {
    let c = Case::new();
    c.run(
        Command::new(CLI).args(["verify", "proof.json", "x.wasm"]),
        Some("Cannot read proof.json"),
    );
}

#[test]
fn invalid_json_stops_before_opening_the_wasm() {
    let c = Case::new();
    fs::write(c.0.join("spec.json"), "{").unwrap();
    c.run(
        Command::new(CLI).args(["verify", "spec.json", "x.wasm"]),
        Some("Invalid specification in spec.json"),
    );
}

#[test]
fn missing_replay_modules_show_the_actual_path() {
    let c = Case::new();
    fs::write(c.0.join("spec.json"), "[]").unwrap();
    c.run(
        Command::new(CLI).args(["verify", "spec.json", "x.wasm"]),
        Some("Cannot read x.wasm"),
    );
}

#[test]
fn build_rejects_a_second_source_file() {
    let c = Case::new();
    c.build(SOURCE, &["other.rt"], Some("rattle-soroban build"));
}

#[test]
fn a_proof_directory_cannot_overlap_the_output_file() {
    let c = Case::new();
    c.build(
        SOURCE,
        &["-o", "out.wasm", "--smt-dir", "out.wasm/proof"],
        Some("rattle-soroban build"),
    );
    assert!(!c.0.join("out.wasm").exists());
}

#[test]
fn a_directory_at_the_output_path_is_preserved_and_staging_is_cleaned() {
    let c = Case::new();
    fs::create_dir(c.0.join("keep.wasm")).unwrap();
    fs::write(c.0.join("keep.wasm/note"), "keep").unwrap();
    c.build(
        SOURCE,
        &["--unverified", "-o", "keep.wasm"],
        Some("Cannot write keep.wasm"),
    );
    assert_eq!(
        fs::read_to_string(c.0.join("keep.wasm/note")).unwrap(),
        "keep"
    );
    assert_eq!(fs::read_dir(&c.0).unwrap().count(), 2);
}

#[test]
fn a_file_blocking_the_output_folder_is_preserved() {
    let c = Case::new();
    fs::write(c.0.join("out"), "keep").unwrap();
    c.build(
        SOURCE,
        &["--unverified"],
        Some("Cannot write out/unverified/test.wasm"),
    );
    assert_eq!(fs::read_to_string(c.0.join("out")).unwrap(), "keep");
}

#[test]
fn missing_legacy_optimizer_does_not_publish_unoptimized_bytes() {
    let c = Case::new();
    let mut cmd = isolated(&c, LEGACY);
    let error = c.run(cmd.arg("--unverified"), Some("Cannot run the Stellar CLI"));
    assert!(error.contains("PATH"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn failure_of_the_bundled_optimizer_includes_stderr() {
    let c = Case::new();
    let mut cmd = isolated(&c, LEGACY);
    executable(
        &c.0.join("bin/stellar"),
        "echo 'optimizer unavailable' >&2\nexit 1",
    );
    let err = c.run(
        cmd.arg("--unverified"),
        Some("Stellar CLI could not optimize"),
    );
    assert!(err.contains("optimizer unavailable"));
}

#[test]
fn a_missing_optimizer_dependency_is_reported_before_optimization() {
    let c = Case::new();
    let mut cmd = isolated(&c, LEGACY);
    executable(
        &c.0.join("bin/stellar"),
        "echo 'library unavailable' >&2\nexit 127",
    );
    let error = c.run(cmd.arg("--unverified"), Some("Cannot run the Stellar CLI"));
    assert!(error.contains("library unavailable"), "{error}");
    assert!(error.contains("PATH"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn a_missing_verifier_dependency_is_a_launch_failure() {
    let c = Case::new();
    let mut cmd = broken(&c, "echo 'runtime unavailable' >&2\nexit 127");
    let error = c.run(&mut cmd, Some("Cannot start the bundled verifier"));
    assert!(error.contains("runtime unavailable"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn a_malformed_prover_argument_cannot_start_verification() {
    let c = Case::new();
    let mut cmd = broken(&c, "echo unexpected_launch >&2");
    // This fails in Command before it can delegate to a platform launcher.
    fs::write(c.0.join("prover/theorem.args"), b"--bad\0option\n").unwrap();
    let error = c.run(&mut cmd, Some("Cannot start the bundled verifier"));
    assert!(!error.contains("unexpected_launch"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn a_missing_guest_launcher_is_a_build_failure() {
    let c = Case::new();
    c.run(
        // Exercise the configured default independently of the caller's timeout.
        isolated(&c, SOURCE).env_remove("RATTLE_PROVER_TIMEOUT_SECONDS"),
        Some("Cannot start the bundled verifier"),
    );
    assert!(!c.out().exists());
}

#[test]
fn an_invalid_timeout_is_explained_before_execution() {
    let c = Case::new();
    c.run(
        isolated(&c, SOURCE).env("RATTLE_PROVER_TIMEOUT_SECONDS", "0"),
        Some("positive integer"),
    );
}

#[test]
fn a_stalled_verifier_is_stopped_and_no_proof_is_published() {
    let c = Case::new();
    let mut cmd = broken(&c, "exec /bin/sleep 60");
    cmd.env("RATTLE_PROVER_TIMEOUT_SECONDS", "1")
        .args(["--smt-dir", "proof"]);
    c.run(&mut cmd, Some("Verification timed out"));
    assert!(!c.out().exists());
    assert!(!c.0.join("proof").exists());
}

#[test]
fn a_zero_exit_without_a_theorem_is_not_success() {
    let c = Case::new();
    c.run(&mut broken(&c, "exit 0"), Some("Verification stopped"));
    assert!(!c.out().exists());
}

#[test]
fn a_verbose_launch_failure_includes_the_guest_diagnostic() {
    let c = Case::new();
    let msg = c.run(
        broken(&c, "echo 'guest stopped' >&2; exit 3").arg("--verbose"),
        Some("did not produce a theorem"),
    );
    assert!(msg.contains("guest stopped"));
}

#[test]
fn an_unproved_obligation_still_blocks_a_valid_wasm_transition() {
    let c = Case::new();
    c.run(
        &mut broken(&c, "echo 'price has goals' >&2; exit 1"),
        Some("Verification inconclusive"),
    );
    assert!(!c.out().exists());
}

#[test]
fn verbose_mode_identifies_an_unproved_obligation_after_wasm_diagnostics() {
    let c = Case::new();
    let msg = c.run(
        broken(&c, "echo 'price has goals' >&2; exit 1").arg("--verbose"),
        Some("price has goals"),
    );
    assert!(msg.contains("Rattle proof input"));
    assert!(!c.out().exists());
}

#[test]
fn a_verified_typed_manifest_describes_restricted_inputs() {
    let c = Case::new();
    let m = compile(SOURCE, true).unwrap();
    fs::write(c.0.join("test.wasm"), m.wasm).unwrap();
    fs::write(
        c.0.join("spec.json"),
        serde_json::to_vec(&m.checks.unwrap().contracts).unwrap(),
    )
    .unwrap();
    let msg = c.run(
        Command::new(CLI).args(["verify", "spec.json", "test.wasm", "--verbose"]),
        None,
    );
    assert!(msg.contains("under preconditions"));
}

#[test]
fn legacy_verbose_replay_describes_ownership_auth_reads_and_emissions() {
    let s = include_str!("fixtures/legacy/counter.rt");
    let m = compile(s, true).unwrap();
    verify_with_report(
        &m.wasm,
        &m.checks.unwrap().contracts,
        None,
        Report { verbose: true },
    )
    .unwrap();
}

#[test]
fn a_directory_in_place_of_the_manifest_stops_replay() {
    let c = Case::new();
    let m = compile(SOURCE, true).unwrap();
    fs::create_dir(c.0.join("spec.json")).unwrap();
    let error = verify_with_report(
        &m.wasm,
        &m.checks.unwrap().contracts,
        Some(&c.0),
        Report::default(),
    )
    .unwrap_err();
    assert_eq!(
        error.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::IsADirectory
    );
    assert!(c.0.join("spec.json").is_dir());
}

#[test]
fn a_relative_output_needs_no_parent_directory() {
    let c = Case::new();
    fs::write(c.0.join("test.rt"), SOURCE).unwrap();
    let output = Command::new(CLI)
        .current_dir(&c.0)
        .args(["build", "test.rt", "--unverified", "-o", "price.wasm"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        fs::read(c.0.join("price.wasm")).unwrap(),
        compile(SOURCE, true).unwrap().wasm
    );
}
