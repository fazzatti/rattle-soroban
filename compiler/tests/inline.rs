//! Build and replay real optimized modules. Test inputs are deliberately
//! independent of the user-facing examples.
mod support;

use rattle_soroban::verifier::{digest, satisfiable, solver_for};
use serde_json::{json, Value};
use std::{fs, process::Command, sync::LazyLock};
use support::case::{Case, CLI};
use support::{load, tagged, Ledger, COUNT};
use z3::{ast::BV, Params, SatResult, Solver};

const SOURCE: &str = r#"#![dialect(Rust)]

#[contract]
pub fn get() -> u32
    ensures { result ≡ old(count) }
{
    storage::get_or_default("count", 0)
}

#[contract]
pub fn add(amount: u32) -> u32
    requires { count + amount <= u32::MAX }
    traps_if { count + amount > u32::MAX }
    ensures { result ≡ old(count) + amount }
    ensures { count ≡ result }
    modifies { count }
{
    let count = storage::get_or_default("count", 0);
    let next = count + amount;
    storage::set("count", next);
    next
}
"#;
const SCORE: &str = r#"#![dialect(Rust)]

#[contract]
pub fn award(points: u32, bonus: u32) -> u32
    requires { score + points + bonus <= u32::MAX }
    traps_if { score + points + bonus > u32::MAX }
    ensures { result == old(score) + points + bonus }
    ensures { score == result }
    modifies { score }
    ensures { result >= old(score) }
{
    let total = storage::get_or_default("score", 0) + (points + bonus);
    storage::set("score", total);
    total
}
"#;

impl Case {
    fn replay(&self, expected_error: Option<&str>) -> String {
        // The independent proof path must work without any executable on PATH.
        self.run(
            Command::new(CLI).env("PATH", &self.0).args([
                "verify",
                "proof/spec.json",
                "out/test.wasm",
            ]),
            expected_error,
        )
    }

    fn manifest(&self) -> Value {
        serde_json::from_slice(&fs::read(self.0.join("proof/spec.json")).unwrap()).unwrap()
    }
}

#[test]
fn inconclusive_solver_result_fails_verification() {
    // A resource limit forces an unknown result without a timing-sensitive test.
    let x = BV::new_const("x", 64);
    let solver = solver_for(&x.bvadd(1u64).bvult(&x)).unwrap();
    let mut params = Params::new();
    params.set_u32("rlimit", 1);
    solver.set_params(&params).unwrap();
    let error = satisfiable(&solver, "add").unwrap_err().to_string();
    assert!(error.contains("? add"), "{error}");
    assert!(error.contains("Verification inconclusive"), "{error}");
    assert!(!error.contains("Z3"));
    assert!(!error.contains("Verification failed"));
    assert!(!error.contains("Counterexample"));
}

#[test]
fn excessive_branching_cannot_publish_a_partial_proof() {
    // Every read branches on presence, with a further trap for a bad tag.
    let mut source =
        String::from("#![dialect(Rust)] #[contract] pub fn f() -> u32 ensures { result == 0 } {");
    for i in 0..13 {
        source.push_str(&format!(r#"let x{i} = storage::get_or_default("x", 0);"#));
    }
    source.push_str("0 }");
    let case = Case::new();
    case.build(
        &source,
        &["--smt-dir", "proof"],
        Some("exceeded 4096 symbolic paths"),
    );
    assert!(!case.out().exists());
    assert!(!case.0.join("proof").exists());
}

#[test]
fn real_wasm_and_exported_queries() {
    let case = Case::new();
    let stdout = case.build(
        SOURCE,
        &["--verify", "--smt-dir", "proof", "--verbose"],
        None,
    );
    assert!(stdout.contains("Z3 UNSAT"));
    assert!(stdout.contains("1 postcondition"));
    assert!(stdout.contains("2 postconditions"));
    let hash = digest(&fs::read(case.out()).unwrap());
    assert!(stdout.contains(&hash));
    case.replay(None);
    for name in ["add", "get"] {
        let query = fs::read_to_string(case.0.join(format!("proof/{name}.smt2"))).unwrap();
        assert!(query.contains(&hash));
        let solver = Solver::new_for_logic("QF_BV").unwrap();
        solver.load_smtlib2(query).unwrap();
        assert_eq!(solver.check(), SatResult::Unsat);
    }
    let spec = case.manifest();
    assert_eq!(spec[1]["args"], json!(["amount"]));
    let post = &spec[1]["clauses"][2];
    assert_eq!(post["left"], json!([{"name": "result"}]));
    assert_eq!(post["right"], json!([{"old": "count"}, {"name": "amount"}]));
}

// Share only compiled bytes. Every execution gets a fresh Wasm instance and store.
static ADD_WASM: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let case = Case::new();
    case.build(SOURCE, &["--verify"], None);
    fs::read(case.out()).unwrap()
});
static AWARD_WASM: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let case = Case::new();
    case.build(SCORE, &["--verify"], None);
    fs::read(case.out()).unwrap()
});
const SCORE_KEY: i64 = 243_257_960_974;

#[test]
fn add_accepts_zero_at_max_and_traps_on_overflow() {
    let (instance, mut store) = load(&ADD_WASM, COUNT);
    let get = instance.get_typed_func::<(), i64>(&store, "get").unwrap();
    let add = instance.get_typed_func::<i64, i64>(&store, "add").unwrap();
    assert_eq!(get.call(&mut store, ()).unwrap(), tagged(0));
    assert_eq!(store.data().value, None);
    assert_eq!(add.call(&mut store, tagged(0)).unwrap(), tagged(0));
    assert_eq!(store.data().value, Some(tagged(0)));
    assert_eq!(add.call(&mut store, tagged(42)).unwrap(), tagged(42));
    assert_eq!(
        add.call(&mut store, tagged(u32::MAX - 42)).unwrap(),
        tagged(u32::MAX)
    );
    assert_eq!(get.call(&mut store, ()).unwrap(), tagged(u32::MAX));
    assert_eq!(add.call(&mut store, tagged(0)).unwrap(), tagged(u32::MAX));
    assert!(add.call(&mut store, tagged(1)).is_err());
    assert_eq!(store.data().value, Some(tagged(u32::MAX)));
    assert_eq!(store.data().writes, 4);
}

#[test]
fn award_traps_on_intermediate_and_final_overflow() {
    let (instance, mut store) = load(&AWARD_WASM, SCORE_KEY);
    let award = instance
        .get_typed_func::<(i64, i64), i64>(&store, "award")
        .unwrap();
    assert_eq!(
        award.call(&mut store, (tagged(11), tagged(7))).unwrap(),
        tagged(18)
    );
    assert_eq!(store.data().value, Some(tagged(18)));
    assert!(award
        .call(&mut store, (tagged(u32::MAX), tagged(1)))
        .is_err());
    assert!(award
        .call(&mut store, (tagged(u32::MAX), tagged(0)))
        .is_err());
    assert_eq!(store.data().value, Some(tagged(18)));
    assert_eq!(store.data().writes, 1);
}

#[test]
fn boolean_argument_traps_before_accessing_storage() {
    let (counter, mut count) = load(&ADD_WASM, COUNT);
    let (score, mut points) = load(&AWARD_WASM, SCORE_KEY);
    let add = counter.get_typed_func::<i64, i64>(&count, "add").unwrap();
    let award = score
        .get_typed_func::<(i64, i64), i64>(&points, "award")
        .unwrap();
    let boolean = 1;
    assert!(add.call(&mut count, boolean).is_err());
    assert!(award.call(&mut points, (boolean, tagged(1))).is_err());
    assert!(award.call(&mut points, (tagged(0), boolean)).is_err());
    assert_eq!(count.data(), &Ledger::default());
    assert_eq!(points.data(), &Ledger::default());
}

#[test]
fn low_reserved_argument_bit_traps_before_accessing_storage() {
    let (counter, mut count) = load(&ADD_WASM, COUNT);
    let (score, mut points) = load(&AWARD_WASM, SCORE_KEY);
    let add = counter.get_typed_func::<i64, i64>(&count, "add").unwrap();
    let award = score
        .get_typed_func::<(i64, i64), i64>(&points, "award")
        .unwrap();
    let raw = tagged(0) | (1 << 8);
    assert!(add.call(&mut count, raw).is_err());
    assert!(award.call(&mut points, (raw, tagged(1))).is_err());
    assert!(award.call(&mut points, (tagged(0), raw)).is_err());
    assert_eq!(count.data(), &Ledger::default());
    assert_eq!(points.data(), &Ledger::default());
}

#[test]
fn high_reserved_argument_bit_traps_before_accessing_storage() {
    let (counter, mut count) = load(&ADD_WASM, COUNT);
    let (score, mut points) = load(&AWARD_WASM, SCORE_KEY);
    let add = counter.get_typed_func::<i64, i64>(&count, "add").unwrap();
    let award = score
        .get_typed_func::<(i64, i64), i64>(&points, "award")
        .unwrap();
    let raw = tagged(7) | (1 << 31);
    assert!(add.call(&mut count, raw).is_err());
    assert!(award.call(&mut points, (raw, tagged(1))).is_err());
    assert!(award.call(&mut points, (tagged(0), raw)).is_err());
    assert_eq!(count.data(), &Ledger::default());
    assert_eq!(points.data(), &Ledger::default());
}

#[test]
fn boolean_count_traps_before_a_write() {
    let (instance, mut store) = load(&ADD_WASM, COUNT);
    let get = instance.get_typed_func::<(), i64>(&store, "get").unwrap();
    let add = instance.get_typed_func::<i64, i64>(&store, "add").unwrap();
    store.data_mut().value = Some(1);
    assert!(get.call(&mut store, ()).is_err());
    assert!(add.call(&mut store, tagged(1)).is_err());
    assert_eq!(store.data().value, Some(1));
    assert_eq!(store.data().writes, 0);
}

#[test]
fn low_reserved_storage_bit_traps_before_a_write() {
    let (instance, mut store) = load(&ADD_WASM, COUNT);
    let get = instance.get_typed_func::<(), i64>(&store, "get").unwrap();
    let add = instance.get_typed_func::<i64, i64>(&store, "add").unwrap();
    let raw = tagged(0) | (1 << 8);
    store.data_mut().value = Some(raw);
    assert!(get.call(&mut store, ()).is_err());
    assert!(add.call(&mut store, tagged(1)).is_err());
    assert_eq!(store.data().value, Some(raw));
    assert_eq!(store.data().writes, 0);
}

#[test]
fn high_reserved_storage_bit_traps_before_a_write() {
    let (instance, mut store) = load(&ADD_WASM, COUNT);
    let get = instance.get_typed_func::<(), i64>(&store, "get").unwrap();
    let add = instance.get_typed_func::<i64, i64>(&store, "add").unwrap();
    let raw = tagged(7) | (1 << 31);
    store.data_mut().value = Some(raw);
    assert!(get.call(&mut store, ()).is_err());
    assert!(add.call(&mut store, tagged(1)).is_err());
    assert_eq!(store.data().value, Some(raw));
    assert_eq!(store.data().writes, 0);
}

#[test]
fn default_output_keeps_solver_details_out_of_the_summary() {
    let case = Case::new();
    let stdout = case.build(SOURCE, &[], None);
    assert!(stdout.starts_with("Verifying test.rt\n\n"), "{stdout}");
    assert!(stdout.contains("✓ get"), "{stdout}");
    assert!(stdout.contains("✓ add"), "{stdout}");
    assert!(stdout.contains("✓ Built out/test.wasm"), "{stdout}");
    assert!(!stdout.contains("Rattle"));
    assert!(!stdout.contains("AnTT"));
    assert!(!stdout.contains("Optimized Wasm"));
    assert!(!stdout.contains("May modify"));
    assert!(!stdout.contains("SHA-256"));
    assert!(!stdout.contains("UNSAT"));
    assert!(!stdout.contains("Z3"));
    assert!(!stdout.contains("symbolic paths"));
}

#[test]
fn automatic_verification_shows_inputs_and_the_failed_postcondition() {
    let case = Case::new();
    let wrong = SOURCE.replace("let next = count + amount;", "let next = count + 1;");
    let message = case.build(&wrong, &[], Some("✗ add"));
    assert!(message.contains("Argument amount  0"), "{message}");
    assert!(message.contains("Initial count    0 (absent)"), "{message}");
    assert!(message.contains("Expected result  0"), "{message}");
    assert!(message.contains("Actual result    1"), "{message}");
    assert!(message.contains("Final count      1"), "{message}");
    assert!(
        message.contains("Line 14   ensures { result == old(count) + amount }"),
        "{message}"
    );
    assert!(
        message.ends_with("Build failed. No new Wasm written.\n"),
        "{message}"
    );
    assert!(!case.out().exists());
}

#[test]
fn rejected_build_preserves_the_previous_module() {
    let case = Case::new();
    case.build(SOURCE, &[], None);
    let previous = fs::read(case.out()).unwrap();
    let wrong = SOURCE.replace("let next = count + amount;", "let next = count + 1;");
    case.build(
        &wrong,
        &["--verify", "--smt-dir", "proof"],
        Some("Counterexample"),
    );
    assert!(!case.0.join("proof").exists());
    assert_eq!(fs::read(case.out()).unwrap(), previous);
}

#[test]
fn reversed_equality_also_shows_the_expected_result() {
    let case = Case::new();
    let src =
        "#![dialect(Rust)] #[contract] pub fn f(x: u32) -> u32 ensures { x + 1 == result } { x }";
    let message = case.build(src, &[], Some("✗ f"));
    assert!(message.contains("Expected result  1"), "{message}");
    assert!(message.contains("Actual result    0"), "{message}");
    assert!(!message.contains("Writes"), "{message}");
}

#[test]
fn a_failed_inequality_does_not_invent_a_unique_expected_result() {
    let case = Case::new();
    let src = "#![dialect(Rust)] #[contract] pub fn f(x: u32) -> u32 ensures { result > x } { x }";
    let message = case.build(src, &[], Some("✗ f"));
    assert!(message.contains("ensures { result > x }"), "{message}");
    assert!(message.contains("Actual result"), "{message}");
    assert!(!message.contains("Expected result"), "{message}");
}

#[test]
fn no_partial_or_vacuous_proof() {
    let case = Case::new();
    for (source, reason) in [
        (
            "#![dialect(Rust)] #[contract] pub fn f() -> u32 { 1 }".to_owned(),
            "missing ensures",
        ),
        (
            r#"#![dialect(Rust)] #[contract] pub fn f() -> &str { "a" }"#.to_owned(),
            "u32 returns only",
        ),
        (
            SOURCE.replace("ensures { result ≡ old(count) }", ""),
            "get: missing ensures",
        ),
        (
            SOURCE.replace("old(count)", "old(typo)"),
            "unknown or misplaced",
        ),
        (
            SOURCE.replace("requires {", "requires { amount < 0 } requires {"),
            "No valid input satisfies the requires condition",
        ),
        (
            SOURCE.replace("traps_if {", "traps_if { amount < 0 } traps_if {"),
            "No valid input satisfies the traps_if condition",
        ),
        (
            SOURCE.replace("amount > u32", "amount >= u32"),
            "overlap or leave a gap",
        ),
        (
            SOURCE.replace("amount <= u32", "amount < u32"),
            "overlap or leave a gap",
        ),
    ] {
        case.build(&source, &["--verify"], Some(reason));
        assert!(!case.out().exists());
    }
}

#[test]
fn wrong_returns_and_writes() {
    let case = Case::new();
    for (before, after, reason) in [
        ("\"count\", 0", "\"count\", 1", "✗ get"),
        (
            "    next\n}",
            "    count\n}",
            "result == old(count) + amount",
        ),
        (
            "set(\"count\", next)",
            "set(\"count\", count)",
            "count == result",
        ),
        (
            "set(\"count\", next)",
            "set(\"other\", next)",
            "Unexpected write to 'other'",
        ),
        (
            "let next =",
            "storage::set(\"count\", count);\n    let next =",
            "write before trap",
        ),
        ("count + amount;", "count + amount + 1;", "✗ add"),
    ] {
        assert!(SOURCE.contains(before));
        case.build(
            &SOURCE.replacen(before, after, 1),
            &["--verify"],
            Some(reason),
        );
        assert!(!case.out().exists());
    }
}

#[test]
fn wasm_only_mutations() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    let original = fs::read(case.out()).unwrap();
    for (before, after, reason) in [
        (
            &b"\x42\xff\xff\xff\xff\x0f"[..],
            &b"\x42\x80\x80\x80\x80\x10"[..],
            "expected a trap",
        ),
        (b"amount", b"amoUnt", "unexpected Soroban interface"),
        (b"\x01l\x01_", b"\x01l\x01?", "unexpected import"),
        (
            b"\x20\x00\xa7\x41\x04\x47",
            b"\x20\x00\xa7\x41\x05\x47",
            "✗ add",
        ),
        // Replace i64.add with valid, unsupported i64.sub.
        (b"\x7c\x22\x00", b"\x7d\x22\x00", "unsupported opcode"),
    ] {
        let positions = original
            .windows(before.len())
            .enumerate()
            .filter_map(|(i, window)| (window == before).then_some(i))
            .collect::<Vec<_>>();
        assert_eq!(positions.len(), 1, "review optimized bytes for {reason}");
        let mut wasm = original.clone();
        wasm[positions[0]..positions[0] + before.len()].copy_from_slice(after);
        fs::write(case.out(), wasm).unwrap();
        case.replay(Some(reason));
    }
}

#[test]
fn partial_precondition_and_total_specification() {
    let case = Case::new();
    let pre = SOURCE.replace("    traps_if { count + amount > u32::MAX }\n", "");
    assert!(case
        .build(&pre, &["--verify"], None)
        .contains("only when preconditions hold"));
    let total = pre.replace("    requires { count + amount <= u32::MAX }\n", "");
    case.build(
        &total,
        &["--verify"],
        Some("unexpected trap under requires"),
    );
}

#[test]
fn pure_function_and_independent_storage_slots() {
    let case = Case::new();
    case.build(
        "#![dialect(Rust)] #[contract] pub fn identity(x: u32) -> u32
                ensures { x == result } { x }",
        &["--verify"],
        None,
    );
    let slots = r#"#![dialect(Rust)]
        #[contract]
        pub fn copy() -> u32
            ensures { result == old(input) }
            ensures { output == result }
            modifies { output }
        {
            let value = storage::get_or_default("input", 0);
            storage::set("output", value);
            value
        }
    "#;
    case.build(slots, &["--verify"], None);
    case.build(
        &slots.replace("old(input)", "old(output)"),
        &["--verify"],
        Some("✗ copy"),
    );
}

#[test]
fn replay_validates_the_manifest_and_module() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    let source = case.manifest();
    let path = case.0.join("proof/spec.json");
    for (pointer, value, reason) in [
        ("/1/clauses/2/left", json!([]), "bad specification sum"),
        ("/1/clauses/2/op", json!("=?"), "unsupported comparison"),
        (
            "/1/clauses/2/right/0",
            json!({"old": "notakey"}),
            "unknown or misplaced",
        ),
        ("/1/clauses", json!([]), "missing ensures"),
        ("/1/args/0", json!("count"), "ambiguous"),
        ("/1/name", json!("../result"), "invalid export name"),
    ] {
        let mut changed = source.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        case.replay(Some(reason));
    }
    fs::write(&path, serde_json::to_vec(&source).unwrap()).unwrap();
    let mut bytes = fs::read(case.out()).unwrap();
    bytes.pop();
    fs::write(case.out(), bytes).unwrap();
    case.replay(Some("Verification stopped. No proof produced."));
}

#[test]
fn replay_can_export_all_proofs_without_external_tools() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    case.run(
        Command::new(CLI).env("PATH", &case.0).args([
            "verify",
            "proof/spec.json",
            "out/test.wasm",
            "--smt-dir",
            "replayed",
        ]),
        None,
    );
    for file in ["spec.json", "get.smt2", "add.smt2"] {
        assert_eq!(
            fs::read(case.0.join("proof").join(file)).unwrap(),
            fs::read(case.0.join("replayed").join(file)).unwrap()
        );
    }
}
