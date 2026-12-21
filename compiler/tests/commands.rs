//! Direct compiler commands used by the Stellar plugin.
#[path = "support/case.rs"]
mod case;
use case::{Case, CLI};
use std::{fs, process::Command};

#[test]
fn the_displayed_version_is_the_release_version() {
    let out = Command::new(CLI).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("rattle-soroban {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn verify_source_checks_both_stages_without_replacing_a_wasm_file() {
    let c = Case::new();
    fs::write(
        c.0.join("test.rt"),
        include_str!("../../examples/hello-world/hello.rt"),
    )
    .unwrap();
    fs::create_dir(c.0.join("out")).unwrap();
    fs::write(c.out(), b"existing module").unwrap();
    let output = c.run(
        Command::new(CLI).args(["verify", "test.rt", "--verbose", "--smt-dir", "rules"]),
        None,
    );
    assert!(output.contains("Rattle / AnTT"));
    assert!(output.contains("Z3"));
    assert!(!output.contains("Built "));
    assert_eq!(fs::read(c.out()).unwrap(), b"existing module");
    assert!(c.0.join("rules/spec.json").is_file());
    assert!(c.0.join("rules/model.rt").is_file());
}

#[test]
fn verify_source_cannot_skip_verification() {
    Case::new().run(
        Command::new(CLI).args(["verify", "test.rt", "--unverified"]),
        Some("always checks"),
    );
}

#[test]
fn verify_source_cannot_publish_a_module() {
    Case::new().run(
        Command::new(CLI).args(["verify", "test.rt", "-o", "test.wasm"]),
        Some("always checks"),
    );
}

#[test]
fn verify_source_rejects_an_incorrect_function_without_creating_output() {
    let c = Case::new();
    fs::write(
        c.0.join("bad.rt"),
        include_str!("../../examples/verification-failures/wrong-increment.rt"),
    )
    .unwrap();
    c.run(
        Command::new(CLI).args(["verify", "bad.rt"]),
        Some("Verification failed"),
    );
    assert!(!c.0.join("out").exists());
}

#[test]
fn the_same_source_supports_a_verified_build_and_an_independent_source_check() {
    let c = Case::new();
    c.build(
        include_str!("../../examples/hello-world/hello.rt"),
        &[],
        None,
    );
    let wasm = fs::read(c.out()).unwrap();
    c.run(Command::new(CLI).args(["verify", "test.rt"]), None);
    assert_eq!(fs::read(c.out()).unwrap(), wasm);
}
