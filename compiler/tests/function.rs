//! A focused proof checks the selected entry and its callees on the full artifact.
#[path = "support/directory.rs"]
mod directory;
use directory::{Case, CLI};
use rattle_soroban::{compile, compile_function, compile_unverified, verifier::verify};
use std::{fs, process::Command};

const COUNTER: &str = include_str!("../../examples/verified-counter/counter.rt");
const MIXED: &str = r#"#![dialect(Rust)]
#![soroban]

fn first(x: u32) -> u32 { next(x) }

#[contract] pub fn next(x: u32) -> u32
    ensures { result == x }
{ x }

#[contract] pub fn bad(x: u32) -> u32
    ensures { result > x }
{ x }

#[contract] pub fn start(x: u32) -> u32
    reads {}
    ensures { result == x }
{ if x == 0 { first(x) } else { next(x) } }
"#;

#[test]
fn selection_preserves_every_export_but_skips_an_unrelated_bad_proof() {
    let selected = compile_function(MIXED, "start").unwrap();
    assert_eq!(selected.wasm, compile_unverified(MIXED).unwrap().wasm);
    let checks = selected.checks.unwrap();
    assert!(checks.rattle_source.contains("claim_start_0"));
    assert!(checks.rattle_source.contains("claim_next_0"));
    assert!(!checks.rattle_source.contains("_bad"));
    checks.verify_wasm(&selected.wasm, None, None).unwrap();
    let err = verify(&selected.wasm, &checks.contracts, None).unwrap_err();
    assert!(err.to_string().contains("✗ bad"), "{err}");
}

#[test]
fn a_bad_public_callee_rejects_a_true_callers_claim() {
    let source = MIXED.replace(
        "fn next(x: u32) -> u32\n    ensures { result == x }",
        "fn next(x: u32) -> u32\n    ensures { result > x }",
    );
    let c = compile_function(&source, "start").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("✗ next") && err.contains("✗ L7"), "{err}");
}

#[test]
fn a_helper_cannot_hide_the_only_path_to_a_public_entry() {
    let source = MIXED.replace("else { next(x) }", "else { x }");
    let c = compile_function(&source, "start").unwrap();
    let checks = c.checks.unwrap();
    assert_eq!(checks.calls.len(), 2);
    assert_eq!(checks.calls[0].caller, "start");
    assert_eq!(checks.calls[0].helpers, ["first"]);
    assert_eq!(checks.calls[1].caller, "first");
    assert_eq!(checks.calls[1].entries, ["next"]);
    assert!(checks.rattle_source.contains("claim_next_0"));
}

#[test]
fn a_private_helpers_effect_is_checked_inside_its_caller() {
    let source = r#"#![dialect(Rust)] #![soroban]
    #[instance] static Count: u32;
    fn save(x: u32) { Count.set(x); }
    #[contract] pub fn run(x:u32) modifies {} { save(x); }"#;
    let c = compile_function(source, "run").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("✗ run") && err.contains("modifies {}"),
        "{err}"
    );
}

#[test]
fn a_focused_proof_uses_the_whole_canonical_wasm() {
    let c = compile_function(MIXED, "start").unwrap();
    let changed = compile_unverified(&MIXED.replace(
        "ensures { result > x }\n{ x }",
        "ensures { result > x }\n{ 9 }",
    ))
    .unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&changed.wasm, None, None)
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("differs from the canonical module"),
        "{err}"
    );
}

#[test]
fn a_partial_proof_cannot_write_whole_contract_evidence_from_the_library() {
    let case = Case::new();
    let c = compile_function(COUNTER, "increment").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, Some(&case.0.join("proof")), None)
        .unwrap_err();
    assert!(err.to_string().contains("whole-contract"), "{err}");
    assert!(!case.0.join("proof").exists());
}

#[test]
fn selecting_a_private_helper_is_an_error() {
    let err = compile_function(MIXED, "first").err().unwrap();
    assert!(err.contains("No public entry point named 'first'"), "{err}");
}

#[test]
fn an_unselected_method_still_has_to_type_check() {
    let source = MIXED.replace(
        "ensures { result > x }\n{ x }",
        "ensures { result > x }\n{ false }",
    );
    let err = compile_function(&source, "start").err().unwrap();
    assert!(err.contains("expected U32, got Bool"), "{err}");
}

#[test]
fn a_typed_callee_must_have_its_own_specification() {
    let source = MIXED.replace("ensures { result == x }\n{ x }", "{ x }");
    let err = compile_function(&source, "start").err().unwrap();
    assert!(err.contains("next needs a specification"), "{err}");
}

#[test]
fn an_unrelated_unannotated_typed_method_can_be_under_development() {
    let source = MIXED.replace("ensures { result > x }", "");
    let selected = compile_function(&source, "start").unwrap();
    selected
        .checks
        .unwrap()
        .verify_wasm(&selected.wasm, None, None)
        .unwrap();
    assert!(compile(&source, true)
        .err()
        .unwrap()
        .contains("bad needs a specification"));
}

#[test]
fn checking_a_single_call_does_not_claim_to_prove_the_remote_contract() {
    let c = compile_function(include_str!("fixtures/fallible_client.rt"), "direct").unwrap();
    let checks = c.checks.unwrap();
    assert_eq!(checks.calls[0].caller, "direct");
    assert_eq!(checks.calls[0].external, ["reserve"]);
    assert!(checks.calls[0].entries.is_empty());
    checks.verify_wasm(&c.wasm, None, None).unwrap();
}

#[test]
fn calls_in_the_old_state_are_local_dependencies_too() {
    let source = "#![dialect(Rust)] #![soroban]
    #[view] fn identity(x: u32) -> u32 { x }
    #[contract] pub fn run(x: u32) -> u32 ensures { result == old(identity(x)) } { x }";
    let c = compile_function(source, "run").unwrap();
    let checks = c.checks.unwrap();
    assert_eq!(checks.calls[0].caller, "run");
    assert_eq!(checks.calls[0].helpers, ["identity"]);
    checks.verify_wasm(&c.wasm, None, None).unwrap();
}

#[test]
fn a_recursive_helper_does_not_make_the_call_walk_loop() {
    let source = "#![dialect(Rust)] #![soroban]
    fn again(x: u32) -> u32 { again(x) }
    #[contract] pub fn run(x: u32) -> u32 ensures { result == x } { again(x) }";
    let err = compile_function(source, "run").err().unwrap();
    assert!(err.contains("recursive"), "{err}");
}

#[test]
fn repeated_group_arguments_identify_the_false_instantiation_even_on_one_line() {
    let source = "#![dialect(Rust)] #![soroban]
    conditions expected(x:u32) { ensures { result == x } }
    #[contract] pub fn run()->u32 apply { expected(1) } apply { expected(2) } { 1 }";
    let c = compile_function(source, "run").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("expected(1) applied on line 3\n    · L2"),
        "{err}"
    );
    assert!(
        err.contains("expected(2) applied on line 3\n    ✗ L2"),
        "{err}"
    );
    assert_eq!(err.matches("Expected result").count(), 1, "{err}");
    assert!(err.contains("Expected result  2"), "{err}");
}

#[test]
fn a_collective_precondition_failure_explains_the_guard() {
    let source = "#![dialect(Rust)] #![soroban]
    #[contract] pub fn run(x:u32)->u32 requires { x >= 1 } requires { x <= 4 }
        ensures { result == x } { assert!(x > 1); x }";
    let c = compile_function(source, "run").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("local guard") && err.contains("requires { x >= 1 }") && !err.contains("✓"),
        "{err}"
    );
}

#[test]
fn grouped_counter_is_focused_in_both_stages() {
    let c = compile_function(COUNTER, "get").unwrap();
    let checks = c.checks.unwrap();
    assert!(checks.rattle_source.contains("fn claim_get_0("));
    assert!(!checks.rattle_source.contains("_restricted_get"));
    checks.verify_wasm(&c.wasm, None, None).unwrap();
}

#[test]
fn numeric_selection_keeps_only_the_requested_projection() {
    let source = "#![dialect(Rust)]
    #[contract] pub fn draft(x:u32)->u32 { x }
    #[contract] pub fn ready(x:u32)->u32 ensures { result == x } { x }";
    let c = compile_function(source, "ready").unwrap();
    let checks = c.checks.unwrap();
    assert!(checks.rattle_source.contains("method_ready"));
    assert!(!checks.rattle_source.contains("draft"));
    checks.verify_wasm(&c.wasm, None, None).unwrap();
    assert!(compile_function(source, "draft")
        .err()
        .unwrap()
        .contains("missing ensures"));
}

#[test]
fn a_misspelled_numeric_export_is_never_a_vacuous_proof() {
    let err = compile_function(
        "#![dialect(Rust)] #[contract] pub fn id(x:u32)->u32 ensures { result == x } { x }",
        "typo",
    )
    .err()
    .unwrap();
    assert!(err.contains("No public entry point named 'typo'"), "{err}");
}

#[test]
fn changing_the_numeric_manifest_cannot_silently_skip_the_selected_method() {
    let c = compile_function(
        "#![dialect(Rust)] #[total] pub fn id(x:u32)->u32 ensures { result ≡ x } { x }",
        "id",
    )
    .unwrap();
    let other = compile(
        "#![dialect(Rust)] #[total] pub fn alt(x:u32)->u32 ensures { result ≡ x } { x }",
        true,
    )
    .unwrap();
    let mut checks = c.checks.unwrap();
    checks.contracts = other.checks.unwrap().contracts;
    let err = checks.verify_wasm(&other.wasm, None, None).unwrap_err();
    assert!(err.to_string().contains("No selected entry"), "{err}");
}

#[test]
fn the_legacy_address_initializer_needs_its_whole_numeric_contract() {
    let source = r#"#![dialect(Rust)] #[contract] pub fn __constructor(owner: Address) {storage::set("owner", owner);}"#;
    assert!(compile_function(source, "__constructor")
        .err()
        .unwrap()
        .contains("legacy address constructor"));
}

#[test]
fn plain_rattle_selection_preserves_source_glyphs_and_ignores_hashes_in_comments() {
    let source = "#![dialect(Rust)]
    #[total] pub fn no()->u32 ensures { result ≡ 1 } { 0 } // #[total]
    #[total] pub fn yes()->u32 ensures { result ≡ 2 } { 2 } /* # */
    #[total] pub fn after()->u32 ensures { result ≡ 0 } { 0 }";
    let c = compile_function(source, "yes").unwrap();
    let text = c.checks.unwrap().rattle_source;
    assert_eq!(
        text.trim(),
        "#![dialect(Rust)]\n#[total] pub fn yes()->u32 ensures { result ≡ 2 } { 2 } /* # */"
    );
}

#[test]
fn cli_checks_each_local_entry_once_and_never_claims_a_full_proof() {
    let case = Case::new();
    fs::write(case.0.join("example.rt"), MIXED).unwrap();
    let out = Command::new(CLI)
        .current_dir(&case.0)
        .args(["verify", "example.rt", "--function", "start", "--verbose"])
        .output()
        .unwrap();
    let log = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success(),
        "{log} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        log.contains("Rattle / AnTT") && log.contains("Canonical Wasm"),
        "{log}"
    );
    assert!(log.contains("first → next"), "{log}");
    assert_eq!(log.matches("✓ next ").count(), 1);
    assert_eq!(log.matches("✓ L").count(), 3, "{log}");
    assert!(
        log.contains("reads {}") && log.contains("Verification complete for start."),
        "{log}"
    );
    assert!(
        !log.contains("✓ bad") && !log.contains("All functions verified."),
        "{log}"
    );
    assert!(!case.0.join("out").exists());
}

#[test]
fn a_real_mixed_counterexample_does_not_grant_any_checkmark() {
    let case = Case::new();
    fs::write(
        case.0.join("bad.rt"),
        include_str!("../../examples/verification-failures/wrong-increment.rt"),
    )
    .unwrap();
    let out = Command::new(CLI)
        .current_dir(&case.0)
        .args(["verify", "bad.rt", "--function", "increment"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(
        log.contains("✗ L18") && log.contains("· L19") && log.contains("Expected result  1"),
        "{log}"
    );
    assert!(
        !String::from_utf8(out.stdout).unwrap().contains("✓"),
        "{log}"
    );
    assert!(!case.0.join("out").exists());
}

#[test]
fn checking_a_grouped_method_shows_the_application_and_every_bound_rule() {
    let case = Case::new();
    fs::write(case.0.join("counter.rt"), COUNTER).unwrap();
    let out = Command::new(CLI)
        .current_dir(&case.0)
        .args(["verify", "--function", "restricted_get", "counter.rt"])
        .output()
        .unwrap();
    let log = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success(),
        "{log} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        log.contains("read_count(GUARDED) applied on line 56")
            && log.contains("✓ L12   reads { instance[key] }")
            && log.contains("✓ L13   ensures { result == old(instance[key]).unwrap_or(0) }"),
        "{log}"
    );
    assert_eq!(log.matches("✓ L").count(), 2, "{log}");
    assert!(!log.contains("read_count(COUNT)"), "{log}");
}

#[test]
fn a_plain_rattle_proof_omits_an_invalid_sibling_in_both_stages() {
    let case = Case::new();
    let source = "#![dialect(Rust)]
    #[total] pub fn broken(x:u32)->u32 ensures { result ≡ x + 1 } { x }
    #[total] pub fn identity(x:u32)->u32 ensures { result ≡ x } { x }";
    fs::write(case.0.join("plain.rt"), source).unwrap();
    let out = Command::new(CLI)
        .current_dir(&case.0)
        .args(["verify", "plain.rt", "--function", "identity", "--verbose"])
        .output()
        .unwrap();
    let log = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success(),
        "{log} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        log.contains("Rattle / AnTT") && log.contains("Optimized Wasm"),
        "{log}"
    );
    assert!(
        log.contains("✓ identity") && !log.contains("broken"),
        "{log}"
    );
}

#[test]
fn loop_conditions_are_listed_under_the_item_check() {
    let case = Case::new();
    let source = "#![dialect(Rust)] #![soroban]
    #[contract] pub fn visit(xs: Vec<u32>)
        reads {}
        reads { for i in 0..xs.len() {} }
    { for i in 0..xs.len() {} }";
    fs::write(case.0.join("loop.rt"), source).unwrap();
    let out = Command::new(CLI)
        .current_dir(&case.0)
        .args(["verify", "loop.rt", "--function", "visit"])
        .output()
        .unwrap();
    let log = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success(),
        "{log} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(log.contains("For each item"), "{log}");
    assert_eq!(log.matches("✓ L").count(), 2, "{log}");
}

#[test]
fn no_partial_proof_can_be_saved_via_the_cli() {
    let case = Case::new();
    let out = Command::new(CLI)
        .current_dir(&case.0)
        .args([
            "verify",
            "test.rt",
            "--function",
            "run",
            "--smt-dir",
            "proof",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("whole-contract"));
    assert!(!case.0.join("proof").exists());
}

#[test]
fn a_build_cannot_be_limited_to_one_entry() {
    let case = Case::new();
    let out = Command::new(CLI)
        .current_dir(&case.0)
        .args(["build", "test.rt", "--function", "run"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("whole contract"));
    assert!(!case.0.join("out").exists());
}

#[test]
fn duplicate_selections_are_rejected() {
    let out = Command::new(CLI)
        .args([
            "verify",
            "test.rt",
            "--function",
            "run",
            "--function",
            "other",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("Select one function"));
}

#[test]
fn a_missing_function_name_is_reported() {
    let out = Command::new(CLI)
        .args(["verify", "test.rt", "--function", "--verbose"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("Provide a public function name"));
}

#[test]
fn saved_module_replay_never_accepts_a_function_filter() {
    let out = Command::new(CLI)
        .args([
            "verify",
            "proof/spec.json",
            "contract.wasm",
            "--function",
            "run",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("No proof produced"));
}

#[test]
fn every_false_postcondition_in_one_witness_is_marked_once() {
    let source = "#![dialect(Rust)] #![soroban]
        #[contract] pub fn run()->u32
            ensures { result == 0 }
            ensures { result == 1 }
            ensures { result > 3 }
        { 0 }";
    let c = compile_function(source, "run").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("· L3") && err.contains("✗ L4") && err.contains("✗ L5"),
        "{err}"
    );
    assert_eq!(err.matches("✗ L").count(), 2);
    assert!(!err.contains("✓"));
}

#[test]
fn the_numeric_checklist_distinguishes_conditions_on_the_same_line() {
    let source = "#![dialect(Rust)]
    #[contract] pub fn run()->u32
        reads {} modifies {} ensures { result == 1 } ensures { result > 1 }
    { 1 }";
    let c = compile_function(source, "run").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("· L3    ensures { result == 1 }"), "{err}");
    assert!(err.contains("✗ L3    ensures { result > 1 }"), "{err}");
    assert_eq!(err.matches("✗ L").count(), 1);
}

#[test]
fn a_numeric_frame_failure_points_to_the_declaration_and_the_unexpected_key() {
    let source = r#"#![dialect(Rust)]
    #[contract] pub fn run(x:u32)->u32
        modifies {}
        ensures { result == x }
    { storage::set("total",x); x }"#;
    let c = compile_function(source, "run").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("✗ L3") && err.contains("Unexpected write to 'total'"),
        "{err}"
    );
    assert!(!err.contains("✓"));
}

#[test]
fn a_bound_failure_in_a_selected_method_keeps_the_limit_diagnostic() {
    let source = "#![dialect(Rust)] #![soroban]
        #[contractevent(step)] struct Step { n:u32 }
        #[contract] pub fn record(count:u32)
            emits { #[bounded(2)] for i in 0..count { Step(i) } }
        { #[bounded(3)] for i in 0..count { Step::emit(i); } }";
    let c = compile_function(source, "record").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("✗ L4") && err.contains("exceeds the stated bound"),
        "{err}"
    );
}

#[test]
fn a_shared_ordered_trace_failure_lists_both_applications_without_blaming_the_last() {
    let source = "#![dialect(Rust)] #![soroban]
        #[contractevent(step)] struct Step { n:u32 }
        conditions publish(n:u32) { emits { Step(n) } }
        #[contract] pub fn record() apply { publish(1) } apply { publish(2) }
        { Step::emit(2); Step::emit(1); }";
    let c = compile_function(source, "record").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("ordered emits trace")
            && err.contains("publish(1)")
            && err.contains("publish(2)"),
        "{err}"
    );
    assert!(!err.contains("✗ L3"), "{err}");
}

#[test]
fn the_vault_groups_local_and_external_dependencies_by_caller() {
    let case = Case::new();
    fs::write(
        case.0.join("vault.rt"),
        include_str!("../../examples/vault/vault.rt"),
    )
    .unwrap();
    let out = Command::new(CLI)
        .current_dir(&case.0)
        .args(["verify", "vault.rt", "--function", "deposit"])
        .output()
        .unwrap();
    let log = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success(),
        "{log} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        log.contains("deposit → preview_deposit, enter (helper), supply_limit (helper)"),
        "{log}"
    );
    assert!(
        log.contains("External calls (caller side only)\n    enter → transfer, transfer_from"),
        "{log}"
    );
    assert!(log.contains("total_assets → balance"), "{log}");
    assert_eq!(log.matches("✓ total_supply ").count(), 1, "{log}");
    assert!(
        log.contains("calls {\n                if assets > 0"),
        "{log}"
    );
    assert!(
        log.contains(",\n                if operator == from"),
        "{log}"
    );
    assert!(!log.contains("✓ withdraw"), "{log}");
}

#[test]
fn long_condition_wrapping_preserves_commas_and_spaces_inside_string_literals() {
    let source = r#"#![dialect(Rust)] #![soroban]
        #[contract] pub fn hello() -> String
            ensures { result == "a very long,  literal with   repeated spaces, commas, { braces }, and enough characters to wrap" }
        { "other" }"#;
    let c = compile_function(source, "hello").unwrap();
    let err = c
        .checks
        .unwrap()
        .verify_wasm(&c.wasm, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(
            "literal with   repeated spaces, commas, { braces }, and enough characters to wrap"
        ),
        "{err}"
    );
    assert_eq!(err.matches("✗ L3").count(), 1, "{err}");
}
