//! Numeric dialect compatibility as the typed surface grows.
use rattle_soroban::{
    compile, compile_unverified,
    report::{Counterexample, Report},
    verifier::{verify, verify_with_report},
};
use z3::{ast::BV, SatResult, Solver};

fn error(s: &str) -> String {
    compile_unverified(&format!("#![dialect(Rust)]\n{s}"))
        .err()
        .expect("invalid contract accepted")
}

#[test]
fn a_dialect_without_a_method_is_empty() {
    let error = error(r#""#);
    assert!(error.contains("expected a contract function"), "{error}");
}

#[test]
fn unknown_rattle_attributes_are_rejected() {
    let error = error(r#"#[library] pub fn read()->u32{1}"#);
    assert!(
        error.contains("expected #[contract] or #[total]"),
        "{error}"
    );
}

#[test]
fn the_plain_rattle_entry_name_is_reserved() {
    let error = error(r#"#[total] pub fn main()->u32{1}"#);
    assert!(error.contains("reserved function name"), "{error}");
}

#[test]
fn the_soroban_namespace_reserves_double_underscores() {
    let error = error(r#"#[contract] pub fn __hidden()->u32{1}"#);
    assert!(error.contains("invalid or reserved export name"), "{error}");
}

#[test]
fn the_owner_key_must_match_the_constructor_argument() {
    let error =
        error(r#"#[contract] pub fn __constructor(owner:Address){storage::set("admin",owner);}"#);
    assert!(error.contains("address key must match"), "{error}");
}

#[test]
fn rebinding_an_input_fails_in_plain_rattle() {
    let error = error(r#"#[total] pub fn run(x:u32)->u32{let x=1;x}"#);
    assert!(error.contains("duplicate binding"), "{error}");
}

#[test]
fn a_string_return_cannot_exceed_the_reserved_scratch_area() {
    let text = "x".repeat(1025);
    let e = error(&format!("#[contract] pub fn greet()->&str{{\"{text}\"}}"));
    assert!(e.contains("string exceeds 1024 bytes"), "{e}");
}

#[test]
fn plain_rattle_cannot_return_a_host_string() {
    let e = error("#[total] pub fn greet()->&str {\"test\"}");
    assert!(e.contains("pure u32 functions"));
}

#[test]
fn larger_arities_generate_their_own_signature() {
    let s = r#"#![dialect(Rust)]
#[contract] pub fn first(a:u32,b:u32,c:u32,d:u32)->u32
    ensures {result==a}
    { a }"#;
    let m = compile(s, true).unwrap();
    verify(&m.wasm, &m.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn an_empty_numeric_storage_frame_is_visible_in_verbose_mode() {
    let s = r#"#![dialect(Rust)]
#[contract] pub fn announce(x:u32)->u32
    reads {}
    modifies {}
    requires {x<50}
    emits { Price }
    ensures {result==x}
    { events::emit("Price", x); x }"#;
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
fn a_storage_equality_does_not_invent_an_expected_return_value() {
    let s = r#"#![dialect(Rust)]
#[contract] pub fn update()->u32
    modifies {price}
    ensures {price == 1}
    { storage::set("price",2); 1 }"#;
    let m = compile(s, true).unwrap();
    let err = verify(&m.wasm, &m.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("price"));
    assert!(!err.contains("Expected result"));
}

#[test]
fn the_report_marks_malformed_numeric_inputs() {
    let solver = Solver::new();
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let mut witness = Counterexample::new(&model);
    witness.argument("amount", &BV::from_u64(3, 64));
    let s = witness.render("buy");
    assert!(s.contains("invalid u32 (0x0000000000000003)"));
}

#[test]
fn the_report_handles_a_value_wider_than_a_machine_word() {
    let solver = Solver::new();
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let mut witness = Counterexample::new(&model);
    let wide = BV::from_u64(1, 64).concat(BV::from_u64(0, 64));
    witness.argument("amount", &wide);
    assert!(witness.render("bid").contains("unknown"));
}

#[test]
fn explanatory_failures_need_no_empty_table() {
    let solver = Solver::new();
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let mut witness = Counterexample::new(&model);
    witness.reason("Missing return path");
    assert!(!witness.render("pay").contains("Counterexample"));
}

#[test]
fn a_repeated_authorization_reports_the_call_count() {
    let s = r#"#![dialect(Rust)]
#[contract] pub fn __constructor(owner:Address){storage::set("owner",owner);}
#[contract] pub fn update()->u32
    requires_auth {owner}
    ensures {result==1}
    {auth::require("owner"); auth::require("owner"); 1}"#;
    let m = compile(s, true).unwrap();
    let err = verify(&m.wasm, &m.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Request authorization exactly once"), "{err}");
}

#[test]
fn the_numeric_constructor_rejects_a_module_with_the_wrong_val_tag() {
    let s = r#"#![dialect(Rust)]
#[contract] pub fn __constructor(owner:Address){storage::set("owner",owner);}
#[contract] pub fn read()->u32 ensures {result==0} {0}"#;
    let mut m = compile(s, true).unwrap();
    let at = m
        .wasm
        .windows(3)
        .position(|b| b == [0x41, 0xcd, 0])
        .unwrap();
    m.wasm[at + 1] = 0xce;
    let err = verify(&m.wasm, &m.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Store the supplied Address once"), "{err}");
}

#[test]
fn a_completely_empty_source_still_has_a_position() {
    let err = compile_unverified("").err().unwrap();
    assert!(err.contains("Line 1"));
}

#[test]
fn inequality_rejects_a_forbidden_result_and_displays_the_operator() {
    let source = r#"#![dialect(Rust)]
#[contract] pub fn price(amount:u32)->u32
    ensures {result != 9}
    { amount }"#;
    let m = compile(source, true).unwrap();
    let reason = verify(&m.wasm, &m.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(reason.contains("result != 9"), "{reason}");
}

#[test]
fn tabs_before_an_invalid_statement_remain_aligned_in_the_excerpt() {
    let message = error("#[contract] pub fn bad() -> u32 {\n\tlet = 1;\n\t0\n}");
    assert!(message.contains('\t'), "{message}");
}

#[test]
fn a_single_path_getter_keeps_its_verified_postcondition() {
    let s = r#"#![dialect(Rust)]
#[total] pub fn identity(x: u32)->u32 ensures { result == x } {x}"#;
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
fn replay_preserves_a_strict_upper_bound_on_a_legacy_counter() {
    let compiled = compile(include_str!("fixtures/legacy/counter.rt"), true).unwrap();
    let rules = compiled.checks.unwrap().contracts;
    let manifest = serde_json::to_vec(&rules).unwrap();
    let replay: Vec<rattle_soroban::verifier::Contract> =
        serde_json::from_slice(&manifest).unwrap();
    assert_eq!(serde_json::to_vec(&replay).unwrap(), manifest);
    verify(&compiled.wasm, &replay, None).unwrap();
}
