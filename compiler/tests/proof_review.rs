//! End-to-end CLI review, evidence binding, replay and comparison.
#[path = "support/directory.rs"]
mod directory;
use directory::{Case, CLI};
use rattle_soroban::{compile, compile_function, review::Violation, verifier::digest};
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

const ECHO: &str = include_str!("../../examples/proof-review/echo.rt");

fn command(c: &Case, args: &[&str], expected: Option<&str>) -> String {
    let out = Command::new(CLI)
        .current_dir(&c.0)
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if let Some(reason) = expected {
        assert!(
            !out.status.success() && text.contains(reason),
            "expected {reason}: {args:?}\n{text}"
        );
    } else {
        assert!(out.status.success(), "{args:?} {text}");
    }
    text
}
fn read(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn write(path: impl AsRef<Path>, data: &Value) {
    fs::write(path, serde_json::to_vec_pretty(data).unwrap()).unwrap();
}

#[test]
fn proof_receipts_require_complete_current_evidence_and_keep_the_old_domain() {
    let c = Case::new();
    let source = c.0.join("current.rt");
    fs::write(&source, ECHO).unwrap();
    let report = command(
        &c,
        &[
            "verify",
            "current.rt",
            "--explain",
            "--expand",
            "--smt-dir",
            "previous",
        ],
        None,
    );
    for line in [
        "Proof scope",
        "Expanded obligations",
        "reads bounded",
        "feasible modeled success",
    ] {
        assert!(report.contains(line), "{report}");
    }
    let receipt = c.0.join("previous/receipt.json");
    let baseline = read(&receipt);
    assert_eq!(baseline["inventory"]["compiler"], env!("CARGO_PKG_VERSION"));
    assert_eq!(baseline["inventory"]["entries"][0]["function"], "echo");
    let retargeted = command(
        &c,
        &[
            "verify",
            "--optimize-for",
            "memory",
            "--smt-dir",
            "memory",
            "current.rt",
            "--compare",
            "previous/receipt.json",
        ],
        None,
    );
    assert!(retargeted.contains("Optimization goal changed"));
    assert!(c.0.join("memory/receipt.json").is_file());
    assert_eq!(read(&receipt), baseline);
    let witness = c.0.join("previous/cases/echo.0.json");
    let case = read(&witness);
    assert_eq!(case["expect"], "sat");
    assert_eq!(case["arguments"]["x"], "7");
    let success = read(c.0.join("previous/cases/echo.1.json"));
    assert_eq!(success["label"], "modeled success");
    assert!(
        success["arguments"]["x"]
            .as_str()
            .unwrap()
            .parse::<u32>()
            .unwrap()
            > 1
    );
    assert!(report.contains("2/2 modeled cases"));
    let args = ["verify", "current.rt", "--compare", "previous/receipt.json"];
    let compare = |new: &str, expected: Option<&str>| {
        fs::write(&source, new).unwrap();
        command(&c, &args, expected)
    };
    let stronger = include_str!("../../examples/proof-review/stronger.rt");
    assert!(compare(stronger, None).contains("Previous guarantees retained"));
    compare(&ECHO.replace("x > 1", "x > 2"), Some("cannot establish"));
    compare(
        &ECHO.replace("requires { x > 1 }", ""),
        Some("cannot establish"),
    );
    compare(&ECHO.replace("cover { x == 7 }", ""), Some("lost cover"));
    compare(&ECHO.replace("reads {}", ""), Some("changed permission"));
    compare(
        &ECHO.replace("result >= x", "result >= 0"),
        Some("cannot establish"),
    );
    compare(&ECHO.replace("echo(", "different("), Some("ABI"));
    fs::write(&source, ECHO).unwrap();
    command(
        &c,
        &[
            "verify",
            "current.rt",
            "--compare",
            "previous/receipt.json",
            "--smt-dir",
            "previous",
        ],
        Some("different directory"),
    );
    assert_eq!(read(&receipt), baseline);
    let mut stale = baseline.clone();
    stale["status"] = json!("unknown");
    write(&receipt, &stale);
    command(&c, &args, Some("stale baseline"));
    write(&receipt, &baseline);
    // A distinct spelling of the same directory cannot cause mixed evidence.
    command(
        &c,
        &["verify", "current.rt", "--smt-dir", "./previous"],
        Some("empty directory"),
    );
    let module = compile(ECHO, true).unwrap();
    let checks = module.checks.unwrap();
    let err = checks
        .verify_wasm(&module.wasm, Some(&c.0.join("previous")), None)
        .unwrap_err();
    assert!(err.to_string().contains("empty directory"), "{err}");
    assert_eq!(read(&receipt), baseline);
    let mut changed = baseline.clone();
    changed["inventory"]["profile"] = json!("sep41@0.5.2");
    write(&receipt, &changed);
    command(&c, &args, Some("missing export allowance"));
    write(&receipt, &baseline);
    let proof = c.0.join("previous/echo.smt2");
    let bytes = fs::read(&proof).unwrap();
    fs::write(&proof, "(check-sat)").unwrap();
    command(&c, &args, Some("changed baseline query"));
    fs::write(&proof, &bytes).unwrap();
    let index_path = c.0.join("previous/queries.json");
    let index = read(&index_path);
    assert_eq!(index["model_sha256"], baseline["inventory"]["model_sha256"]);
    let unit = &index["units"]["echo"];
    let claims = unit["claims"].as_array().unwrap();
    assert_eq!(claims.len() as u64, unit["obligations"].as_u64().unwrap());
    assert!(claims
        .iter()
        .any(|item| item["origin"]["group"] == "requires"));
    assert!(claims
        .iter()
        .any(|item| item["violation"].as_str().unwrap().contains("ensures")));
    let mut altered = index.clone();
    let rebind = |index: &Value| {
        write(&index_path, index);
        let mut copy = baseline.clone();
        copy["queries_sha256"] = json!(digest(&fs::read(&index_path).unwrap()));
        write(&receipt, &copy);
    };
    altered["queries"] = json!({});
    rebind(&altered);
    command(&c, &args, Some("incomplete proof index"));
    let mut altered = index.clone();
    fs::write(&proof, "(assert false)\n(check-sat)\n").unwrap();
    altered["queries"]["echo.smt2"] = json!(digest(&fs::read(&proof).unwrap()));
    rebind(&altered);
    command(&c, &args, Some("invalid counterexample query"));
    fs::write(&proof, &bytes).unwrap();
    let mut altered = index.clone();
    let mut bad = case.clone();
    bad["expect"] = json!("unknown");
    write(&witness, &bad);
    altered["cases"]["cases/echo.0.json"] = json!(digest(&fs::read(&witness).unwrap()));
    rebind(&altered);
    command(&c, &args, Some("invalid or incomplete witness"));
}

#[test]
fn a_focused_result_cannot_turn_into_a_full_receipt() {
    let c = Case::new();
    let m = compile_function(ECHO, "echo").unwrap();
    let checks = m.checks.unwrap();
    let review = checks.review(&m.wasm, None, None).unwrap();
    review.expand();
    review.explain();
    let rattle_soroban::prover::Verdict::Proved(theorem) =
        rattle_soroban::prover::prove(&checks.rattle_source, false).unwrap()
    else {
        panic!("expected a fresh theorem")
    };
    assert!(review
        .verify(&theorem, &checks, &m.wasm, Some(&c.0), None)
        .is_err());
    let other = compile(&ECHO.replace("echo", "another"), true).unwrap();
    assert!(review
        .verify(&theorem, &checks, &other.wasm, None, None)
        .unwrap_err()
        .to_string()
        .contains("same check"));
    assert!(checks
        .review(&other.wasm, None, None)
        .err()
        .unwrap()
        .to_string()
        .contains("exports"));
    let mut swapped = other.checks.unwrap();
    swapped.rattle_source = String::new();
    assert!(swapped
        .review(&other.wasm, None, None)
        .err()
        .unwrap()
        .to_string()
        .contains("model"));
    assert!(checks.review(&m.wasm, None, Some("sep41@0.5.2")).is_err());
    assert!(!c.0.join("receipt.json").exists());
    let fixture = ECHO.replace(
        "requires { x > 1 }",
        "requires { x > 1 }\n    ensures { x != 0 }",
    );
    fs::write(c.0.join("test.rt"), fixture).unwrap();
    command(
        &c,
        &[
            "verify",
            "--explain",
            "test.rt",
            "--function",
            "echo",
            "--optimize-for",
            "memory",
        ],
        None,
    );
    command(
        &c,
        &["build", "test.rt", "--unverified", "--explain"],
        Some("requires verification"),
    );
    command(
        &c,
        &["verify", "test.rt", "--profile", "unregistered"],
        Some("unknown verification profile"),
    );
    command(
        &c,
        &["verify", "test.rt", "--counterexample"],
        Some("Rattle Soroban"),
    );
}

const WRONG: &str = include_str!("../../examples/proof-review/wrong.rt");

#[test]
fn a_negative_case_is_reproducible_and_does_not_publish_a_guest() {
    let c = Case::new();
    fs::write(c.0.join("test.rt"), WRONG).unwrap();
    let args = ["verify", "test.rt", "--counterexample", "bad.json"];
    command(&c, &args, Some("wrong"));
    let bad = c.0.join("bad.json");
    let original = read(&bad);
    assert_eq!(original["observations"][0][1], "-3");
    command(&c, &args, Some("Cannot save a new counterexample"));
    assert_eq!(original, read(&bad));
    let host = c.0.join("replay.rs");
    let output = command(
        &c,
        &[
            "replay-case",
            "test.rt",
            "bad.json",
            "--host-test",
            "replay.rs",
        ],
        None,
    );
    assert!(output.contains("Reproduced a failing model"));
    let test = fs::read_to_string(&host).unwrap();
    syn::parse_file(&test).unwrap();
    assert!(test.contains("assert_eq!(actual, -3i32)"));
    assert!(!c.0.join("out").exists());
    let replay = ["replay-case", "test.rt", "bad.json"];
    for (key, replacement, reason) in [
        ("wasm_sha256", json!("invalid"), "does not match"),
        ("failed", json!([[888, "anything"]]), "unknown obligation"),
        ("observations", json!([]), "incomplete observation"),
    ] {
        let mut fixture = original.clone();
        fixture[key] = replacement;
        write(&bad, &fixture);
        command(&c, &replay, Some(reason));
    }
    for (value, reason) in [
        ("arbitrary", "invalid observation"),
        ("2", "do not reproduce"),
    ] {
        let mut fixture = original.clone();
        fixture["observations"][0][1] = json!(value);
        write(&bad, &fixture);
        command(&c, &replay, Some(reason));
    }
    write(&bad, &original);
    fs::write(
        c.0.join("test.rt"),
        WRONG.replace("result == 0", "result == 2"),
    )
    .unwrap();
    command(&c, &replay, Some("does not match"));
    command(
        &c,
        &[
            "replay-case",
            "test.rt",
            "bad.json",
            "--optimize-for",
            "invalid",
        ],
        Some("Rattle Soroban"),
    );
    command(
        &c,
        &["replay-case", "test.rt", "bad.json", "--unknown"],
        Some("Rattle Soroban"),
    );
    command(
        &c,
        &[
            "replay-case",
            "test.rt",
            "bad.json",
            "--optimize-for",
            "memory",
        ],
        Some("does not match"),
    );
    command(
        &c,
        &[
            "replay-case",
            "test.rt",
            "bad.json",
            "--optimize-for",
            "cpu",
        ],
        Some("does not match"),
    );
}

fn capture(c: &Case, source: &str, host: bool) -> String {
    let m = compile(source, true).unwrap();
    let checks = m.checks.unwrap();
    let mut failure = checks.verify_wasm(&m.wasm, None, None).unwrap_err();
    let case = c.0.join("case.json");
    let test = c.0.join("test.rs");
    failure
        .downcast_mut::<Violation>()
        .unwrap_or_else(|| panic!("no witness for {source}"))
        .save(&checks, &case)
        .unwrap();
    let result = checks.replay_case(&m.wasm, &case, Some(&test));
    if host {
        result.unwrap_or_else(|e| panic!("{source} failed to export: {e}"));
        let code = fs::read_to_string(test).unwrap();
        syn::parse_file(&code).unwrap();
        code
    } else {
        let err = result.unwrap_err();
        assert!(err.to_string().contains("host replay"), "{err}");
        checks.replay_case(&m.wasm, &case, None).unwrap()
    }
}

#[test]
fn the_host_test_offer_is_limited_to_representable_cases() {
    let s = |f: &str| format!("#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn {f}");
    assert!(capture(
        &Case::new(),
        &s("simple()->bool ensures { !result } {true}"),
        true
    )
    .contains("actual, true"));
    assert!(capture(
        &Case::new(),
        &s("choose(flag:bool)->bool ensures { result!=flag } {if flag {true} else {false}}"),
        true
    )
    .contains("bool"));
    capture(
        &Case::new(),
        &s("address(a:Address)->Address ensures {result!=a} {a}"),
        false,
    );
    let quote=s("quote(asset:Address)->i128 calls { price: token::balance(asset,asset) } ensures {result==0} { token::balance(asset,asset) }");
    capture(&Case::new(), &quote, false);
    let ledger="#![dialect(Rust)]\n#![soroban]\n#[persistent] static V:Table<Address,u32>;
        #[contract] pub fn touch(a:Address)->u32 reads { V[a] } ensures {result==0} { V.get_or(a,0) }";
    capture(&Case::new(), ledger, false);
    capture(
        &Case::new(),
        &s("__constructor() reads {} {} #[contract] pub fn echo(n:u32)->u32 ensures {result!=n} {n}"),
        false,
    );
    let pure = s("old_value(n:u32)->u32 ensures { result != old(n) } { n }");
    capture(&Case::new(), &pure, true);
    let allowed = "#![dialect(Rust)]\n#![soroban]\n#[persistent] static Price:Table<u32,u32>;
       #[contract] pub fn price(n:u32)->u32 reads { Price[n] } ensures { result != n } {n}";
    capture(&Case::new(), allowed, true);
}

#[test]
fn show_the_actual_token_bindings_and_the_different_scope_of_a_focused_check() {
    let token = include_str!("../../examples/sep41/token.rt");
    let c = Case::new();
    fs::write(c.0.join("token.rt"), token).unwrap();
    let report = command(
        &c,
        &[
            "verify",
            "token.rt",
            "--profile",
            "sep41@0.5.2",
            "--expand",
            "--explain",
        ],
        None,
    );
    for term in [
        "Checked profile sep41@0.5.2",
        "owner = from",
        "self_transfer",
        "one_ledger_late",
        "invariant {",
        "Allowance[pair(",
    ] {
        assert!(report.contains(term), "missing {term} in {report}");
    }
    let focused = compile_function(token, "transfer_from").unwrap();
    let review = focused
        .checks
        .unwrap()
        .review(&focused.wasm, None, None)
        .unwrap();
    review.expand();
    review.explain();
}

#[test]
fn comparison_retains_the_invariant_and_post_storage_even_for_read_only_code() {
    const SHARES: &str = r#"#![dialect(Rust)]
#![soroban]
#[instance] static Supply:i128;
#[persistent] static Shares:Table<Address,i128>;
invariant { Supply == sum(Shares) }
#[contract] pub fn __constructor() modifies { Supply } { Supply.set(0); }
#[contract] pub fn balance(owner:Address) -> i128
    reads { Shares[owner] }
    ensures { Shares[owner] == old(Shares[owner]) }
{ Shares.get_or(owner,0) }
#[contract] pub fn echo(text: Symbol) -> Symbol ensures { result == text } { text }
"#;
    let c = Case::new();
    let file = c.0.join("shares.rt");
    let original = SHARES.replace("invariant { Supply == sum(Shares) }", "");
    fs::write(&file, &original).unwrap();
    command(&c, &["verify", "shares.rt", "--smt-dir", "before"], None);
    fs::write(&file, SHARES).unwrap();
    let changes = command(
        &c,
        &[
            "verify",
            "shares.rt",
            "--compare",
            "before/receipt.json",
            "--smt-dir",
            "after",
        ],
        None,
    );
    assert!(changes.contains("added invariant"), "{changes}");
    let receipt = read(c.0.join("after/receipt.json"));
    for (candidate, reason) in [
        (original, "lost invariant"),
        (
            SHARES.replace("old(Shares[owner])", "Shares[owner]"),
            "balance: cannot establish",
        ),
        (
            SHARES.replace("result == text", "result == result"),
            "echo: cannot establish",
        ),
    ] {
        fs::write(&file, candidate).unwrap();
        command(
            &c,
            &[
                "verify",
                "shares.rt",
                "--compare",
                "after/receipt.json",
                "--smt-dir",
                "candidate",
            ],
            Some(reason),
        );
        assert!(!c.0.join("candidate/receipt.json").exists());
        assert_eq!(read(c.0.join("after/receipt.json")), receipt);
    }
}

#[test]
fn a_profile_checks_the_event_even_if_local_promises_allow_it() {
    const TOKEN: &str = include_str!("../../examples/sep41/token.rt");
    const PROFILE: &str = "sep41@0.5.2";
    let source = TOKEN
        .replace(
            "Approve(from, spender, amount, live_until_ledger)",
            "Approve(from, spender, 0, live_until_ledger)",
        )
        .replace(
            "Approve { owner: from, spender, amount, live_until_ledger }.publish",
            "Approve { owner: from, spender, amount: 0, live_until_ledger }.publish",
        );
    let c = Case::new();
    let file = c.0.join("token.rt");
    fs::write(&file, source).unwrap();
    command(
        &c,
        &[
            "verify",
            "token.rt",
            "--profile",
            PROFILE,
            "--counterexample",
            "case.json",
            "--smt-dir",
            "wrong",
        ],
        Some("required topics"),
    );
    assert!(!c.0.join("wrong/receipt.json").exists());
    let replay = command(&c, &["replay-case", "token.rt", "case.json"], None);
    assert!(replay.contains("required topics"), "{replay}");
    command(
        &c,
        &[
            "replay-case",
            "token.rt",
            "case.json",
            "--host-test",
            "forbidden.rs",
        ],
        Some("host replay"),
    );
    assert!(!c.0.join("forbidden.rs").exists());

    // Rebinding the recorded checksums cannot turn a previous local proof
    // into a profile proof. The baseline must pass the profile independently.
    command(&c, &["verify", "token.rt", "--smt-dir", "unprofiled"], None);
    let receipt_path = c.0.join("unprofiled/receipt.json");
    let index_path = c.0.join("unprofiled/queries.json");
    let mut receipt = read(&receipt_path);
    let mut index = read(&index_path);
    receipt["inventory"]["profile"] = json!(PROFILE);
    index["profile"] = json!(PROFILE);
    write(&index_path, &index);
    receipt["queries_sha256"] = json!(digest(&fs::read(&index_path).unwrap()));
    write(&receipt_path, &receipt);
    fs::write(&file, TOKEN).unwrap();
    command(
        &c,
        &[
            "verify",
            "token.rt",
            "--profile",
            PROFILE,
            "--compare",
            "unprofiled/receipt.json",
            "--smt-dir",
            "candidate",
        ],
        Some("required topics"),
    );
    assert!(!c.0.join("candidate/receipt.json").exists());
}
