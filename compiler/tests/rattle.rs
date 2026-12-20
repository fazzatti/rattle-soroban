//! Exercise the real upstream proof boundary and the Soroban translation.
#[path = "support/case.rs"]
mod case;

use case::{Case, CLI};
use rattle_soroban::{compile, compile_unverified};
use std::{fs, process::Command};

const PLAIN: &str = "#![dialect(Rust)]

#[total]
pub fn identity(x: u32) -> u32
    ensures { result ≡ x }
{
    x
}
";

#[test]
fn plain_rattle_reaches_the_prover_verbatim() {
    let case = Case::new();
    let output = case.build(PLAIN, &["--smt-dir", "proof", "--verbose"], None);
    assert!(output.contains("✓ Rattle / AnTT"), "{output}");
    assert!(output.contains("Optimized Wasm"), "{output}");
    assert!(output.contains("Z3 UNSAT"), "{output}");
    let model = fs::read_to_string(case.0.join("proof/model.rt")).unwrap();
    assert_eq!(model, PLAIN);
    assert!(case.out().is_file());
}

#[test]
fn upstream_rejects_a_false_postcondition_in_an_uncalled_function() {
    let case = Case::new();
    let bad = PLAIN.replace("result ≡ x", "result ≡ x + 1");
    let error = case.build(
        &bad,
        &["--smt-dir", "proof", "--verbose"],
        Some("Rattle / AnTT"),
    );
    assert!(error.contains("`identity` has goals"), "{error}");
    assert!(error.contains("goal returns"), "{error}");
    assert!(!case.out().exists());
    assert!(!case.0.join("proof").exists());
}

#[test]
fn missing_prover_resources_cannot_publish_a_verified_build() {
    let case = Case::new();
    fs::write(case.0.join("test.rt"), PLAIN).unwrap();
    fs::create_dir(case.0.join("bin")).unwrap();
    let cli = case.0.join("bin/rattle-soroban");
    fs::copy(CLI, &cli).unwrap();
    let error = case.run(
        Command::new(cli).args(["build", "test.rt"]),
        Some("Verification resources missing"),
    );
    assert!(error.contains("make compiler"));
    assert!(!case.out().exists());
}

#[test]
fn unverified_compilation_omits_both_proof_inputs() {
    let unverified = compile_unverified(PLAIN).unwrap();
    assert!(unverified.checks.is_none());
    assert_eq!(unverified.wasm, compile(PLAIN, true).unwrap().wasm);
}

#[test]
fn plain_rattle_rejects_soroban_operations() {
    let src = PLAIN.replace("    x\n", "    storage::set(\"x\", x);\n    x\n");
    let err = compile_unverified(&src).err().unwrap();
    assert!(err.contains("pure u32 functions"), "{err}");
}

#[test]
fn plain_rattle_cannot_silently_be_rewritten_by_a_soroban_method() {
    let src =
        format!("{PLAIN}\n#[contract] pub fn read() -> u32 ensures {{ result == 0 }} {{ 0 }}");
    let err = compile(&src, true).err().unwrap();
    assert!(err.contains("separate files"), "{err}");
}

#[test]
fn a_constructor_alone_cannot_claim_a_numeric_proof() {
    let src = r#"#![dialect(Rust)]
        #[contract] pub fn __constructor(owner: Address) { storage::set("owner", owner); }"#;
    let err = compile(src, true).err().unwrap();
    assert!(err.contains("at least one u32 method"), "{err}");
}

#[test]
fn counter_model_uses_the_actual_arithmetic_and_tracks_the_updated_slot() {
    let src = include_str!("../../examples/verification-failures/wrong-increment.rt");
    let model = compile(src, true).unwrap().checks.unwrap().rattle_source;
    assert!(model.contains("requires { slot_count.old < 4294967295 }"));
    assert!(model.contains("ensures { result ≡ slot_count.old + 1 }"));
    assert!(model.contains("ensures { slot_count.new ≡ result }"));
    assert!(model.contains("let v1: u32 = (v0 + 2);"));
    assert!(model.contains("*slot_count = v1;"));
}

#[test]
fn a_nonzero_fallback_applies_only_before_the_first_write() {
    let src = r#"#![dialect(Rust)]
        #[contract] pub fn save() -> u32
            modifies { x }
            ensures { result == x }
        {
            let n = storage::get_or_default("x", 3);
            storage::set("x", n);
            storage::get_or_default("x", 4)
        }"#;
    let model = compile(src, true).unwrap().checks.unwrap().rattle_source;
    assert!(model.contains("present_x ≡ 0 → slot_x.old ≡ 0"));
    assert!(model.contains("if present_x == 0 { 3 }"));
    assert!(model.contains("*slot_x = v0;\n    *slot_x"));
}

#[test]
fn the_emitted_module_needs_no_object_linker() {
    let wasm = compile(PLAIN, true).unwrap().wasm;
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
    let sections: Vec<_> = wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .filter_map(|section| match section.unwrap() {
            wasmparser::Payload::CustomSection(section) => Some(section.name()),
            _ => None,
        })
        .collect();
    assert_eq!(sections, ["contractspecv0", "contractenvmetav0"]);
}
