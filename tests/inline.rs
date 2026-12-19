//! Build and replay real optimized modules. Test inputs are deliberately
//! independent of the two user-facing examples.
use rattle_soroban::verifier::{digest, satisfiable, solver_for};
use serde_json::{json, Value};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use z3::{ast::BV, Params, SatResult, Solver};

const CLI: &str = env!("CARGO_BIN_EXE_rattle-soroban");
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
    ensures { result >= old(score) }
{
    let total = storage::get_or_default("score", 0) + (points + bonus);
    storage::set("score", total);
    total
}
"#;

struct Case(PathBuf);

impl Case {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "rattle-test-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn out(&self) -> PathBuf {
        self.0.join("out/test.wasm")
    }

    fn run(&self, command: &mut Command, expected_error: Option<&str>) -> String {
        let result = command.current_dir(&self.0).output().unwrap();
        let stdout = String::from_utf8(result.stdout).unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        if let Some(reason) = expected_error {
            assert!(!result.status.success(), "unexpected acceptance: {stdout}");
            assert!(
                stderr.contains(reason),
                "expected {reason}: {stdout}\n{stderr}"
            );
            assert!(!stdout.contains("PASS:"));
            stderr
        } else {
            assert!(result.status.success(), "{stdout}\n{stderr}");
            assert!(stdout.contains("PASS:"), "{stdout}");
            stdout
        }
    }

    fn build(&self, source: &str, flags: &[&str], expected_error: Option<&str>) -> String {
        fs::write(self.0.join("test.rt"), source).unwrap();
        self.run(
            Command::new(CLI).args(["build", "test.rt"]).args(flags),
            expected_error,
        )
    }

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

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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
    assert!(error.contains("add: solver returned unknown"), "{error}");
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
    let stdout = case.build(SOURCE, &["--verify", "--smt-dir", "proof"], None);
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
    assert!(case
        .build(SCORE, &["-o", "score.wasm", "--verify"], None)
        .contains("award: UNSAT"));
    let js = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/execute_inline.mjs");
    let status = Command::new("node")
        .arg(js)
        .arg(case.out())
        .arg(case.0.join("score.wasm"))
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn automatic_verification_and_diagnostic() {
    let case = Case::new();
    let wrong = SOURCE.replace("let next = count + amount;", "let next = count + 1;");
    let message = case.build(&wrong, &[], Some("add: counterexample"));
    assert!(message.contains("amount=0"), "{message}");
    assert!(
        message.contains("before {count=absent}, result=1, after {count=1}"),
        "{message}"
    );
    assert!(
        message.contains("line 14: ensures { result == old(count) + amount }"),
        "{message}"
    );
    assert!(!case.out().exists());
    case.build(SOURCE, &[], None);
    let previous = fs::read(case.out()).unwrap();
    case.build(
        &wrong,
        &["--verify", "--smt-dir", "proof"],
        Some("counterexample"),
    );
    assert!(!case.0.join("proof").exists());
    assert_eq!(fs::read(case.out()).unwrap(), previous);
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
            "unsatisfiable requires",
        ),
        (
            SOURCE.replace("traps_if {", "traps_if { amount < 0 } traps_if {"),
            "unsatisfiable traps_if",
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
        ("\"count\", 0", "\"count\", 1", "get: counterexample"),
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
            "write outside",
        ),
        (
            "let next =",
            "storage::set(\"count\", count);\n    let next =",
            "write before trap",
        ),
        (
            "count + amount;",
            "count + amount + 1;",
            "add: counterexample",
        ),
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
            "add: counterexample",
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
        .contains("only under requires"));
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
        Some("copy: counterexample"),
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
    case.replay(Some("REJECT:"));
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
