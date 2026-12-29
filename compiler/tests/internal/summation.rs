//! Negative tests for the recognizer and the independent inductive checks.
use super::*;

fn program(ty: &str, body: &str) -> Program {
    crate::soroban::build(&format!(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub fn total(n: {ty}) -> {ty} reads {{}} {{
    {body}
}}"#
    ))
    .unwrap()
}

const DIRECT: &str = "let mut x=0; for k in 0..n { x+=k; } x";
const FUSED: &str =
    "let mut a=alloc::vec![]; (0..n).for_each(|j| a.push(j)); let mut x=0; for k in a { x+=k; } x";

#[test]
fn direct_and_forwarded_ranges_get_a_proof_only_checked_result() {
    for ty in ["u32", "u64"] {
        for body in [DIRECT, FUSED] {
            let p = program(ty, body);
            let m = &p.methods[0];
            let before = m.code.clone();
            let proof = units(&p, &[m]).unwrap();
            assert_eq!(proof.len(), 1);
            assert!(matches!(
                proof[0].method.code.last(),
                Some(Step::Call(Call {
                    op: Op::Convert,
                    ..
                }))
            ));
            assert_eq!(before, m.code);
        }
    }
}

fn rejected(change: impl FnOnce(&mut Method)) {
    let mut p = program("u32", FUSED);
    change(&mut p.methods[0]);
    assert!(summary(&p, &p.methods[0]).unwrap().is_none());
}

fn loop_parts(m: &mut Method) -> (&mut Code, &mut Code) {
    let [.., Step::While(guard, body), _, _] = &mut m.code[..] else {
        panic!("missing summation loop");
    };
    (guard, body)
}

#[test]
fn the_summary_requires_a_single_same_width_unsigned_argument() {
    let signed = program("i32", DIRECT);
    assert!(summary(&signed, &signed.methods[0]).unwrap().is_none());
    let mut p = program("u32", DIRECT);
    p.defs
        .functions
        .get_mut("total")
        .unwrap()
        .args
        .push(("other".into(), Ty::U32));
    assert!(summary(&p, &p.methods[0]).unwrap().is_none());
    let mut p = program("u32", DIRECT);
    p.defs.functions.get_mut("total").unwrap().ret = Ty::U64;
    assert!(summary(&p, &p.methods[0]).unwrap().is_none());
    rejected(|m| m.locals[2] = Ty::U64);
}

#[test]
fn the_cursor_bound_total_input_and_copy_have_disjoint_roles() {
    rejected(|m| loop_parts(m).1[1] = Step::Set(2));
    rejected(|m| loop_parts(m).0[0] = Step::Get(0));
    rejected(|m| loop_parts(m).0[1] = Step::Get(2));
    rejected(|m| *m.code.last_mut().unwrap() = Step::Get(2));
    rejected(|m| loop_parts(m).1[0] = Step::Get(3));
    rejected(|m| m.code[5] = Step::Get(4));
}

#[test]
fn a_changed_prologue_test_step_or_epilogue_cannot_match() {
    rejected(|m| m.code[1] = Step::Drop);
    rejected(|m| loop_parts(m).0.clear());
    rejected(|m| loop_parts(m).0[2] = Step::Drop);
    rejected(|m| loop_parts(m).1.push(Step::Invoke("other".into())));
    rejected(|m| m.code.push(Step::Drop));
}

// Bypass recognition to check that the prover also rejects a bad
// transition, a wrong summary, and a summary that erases overflow.
fn fails(label: &str, change: impl FnOnce(&mut Code, &mut Code, &mut Code, &mut Code)) {
    let p = program("u32", DIRECT);
    let m = &p.methods[0];
    let sig = &p.defs.functions["total"];
    let mut reduction = recognize(sig, m).unwrap();
    let mut init = reduction.init.to_vec();
    let mut test = reduction.test.to_vec();
    let mut body = reduction.body.to_vec();
    let mut candidate = reduction.candidate(sig);
    change(&mut init, &mut test, &mut body, &mut candidate);
    reduction.init = &init;
    reduction.test = &test;
    reduction.body = &body;
    let error = reduction.check(&p, m, &candidate).unwrap_err();
    assert!(error.contains(label), "expected {label}, got {error}");
}

fn operation(step: &mut Step) -> &mut Op {
    let Step::Call(call) = step else {
        panic!("missing call")
    };
    &mut call.op
}

#[test]
fn every_induction_obligation_rejects_a_counterexample() {
    fails("base", |init, _, _, _| {
        *operation(&mut init[3]) = Op::Literal("1".into())
    });
    fails("test", |_, test, _, _| {
        *operation(&mut test[2]) = Op::Arithmetic("<=".into())
    });
    fails("checked_additions", |_, _, body, _| {
        *operation(&mut body[2]) = Op::Arithmetic("wrapping_add".into())
    });
    fails("step", |_, _, body, _| {
        *operation(&mut body[9]) = Op::Literal("0".into())
    });
    fails("overflow", |_, _, _, candidate| {
        *operation(candidate.last_mut().unwrap()) = Op::IntCast
    });
    fails("exit", |_, _, _, candidate| {
        let sub = candidate
            .iter_mut()
            .find(
                |step| matches!(step, Step::Call(Call { op: Op::Arithmetic(op), .. }) if op == "-"),
            )
            .unwrap();
        *operation(sub) = Op::Arithmetic("+".into());
    });
    fails("stack", |_, _, body, _| body.extend(Expr::void().code));
}

fn source(rules: &str) -> String {
    format!(
        r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{{contract, contractimpl, Env}};
extern crate alloc;
#[contract]
pub struct AllocContract;
#[contractimpl]
impl AllocContract {{
    /// Allocates a temporary vector holding values (0..count), then computes and returns their sum.
    pub fn sum(_env: Env, count: u32) -> u32
        {rules}
    {{
        let mut v1 = alloc::vec![];
        (0..count).for_each(|i| v1.push(i));

        let mut sum = 0;
        for i in v1 {{
            sum += i;
        }}

        sum
    }}
}}
"#
    )
}

fn rules() -> &'static str {
    include_str!("../parity/stellar/rules/alloc.rules")
        .strip_prefix("fn sum\n")
        .unwrap()
}

#[test]
fn the_reviewed_alloc_rules_check_the_unmodified_executable_and_replay() {
    let guest = crate::compile_unverified(&source("")).unwrap();
    let proved = crate::compile(&source(rules()), true).unwrap();
    assert_eq!(proved.wasm, guest.wasm);
    let checks = proved.checks.unwrap();
    assert!(
        checks.rattle_source.contains("claim_sum_0"),
        "{}",
        checks.rattle_source
    );
    crate::verifier::verify(&guest.wasm, &checks.contracts, None).unwrap();
}

#[test]
fn changing_either_side_of_the_checked_overflow_boundary_is_detected() {
    for (from, to, label) in [
        ("<= 92682", "<= 92683", "preconditions"),
        ("> 92682", ">= 92682", "traps_if"),
        ("/ 2u64", "/ 2u64 + 1u64", "ensures"),
    ] {
        let module = crate::compile(&source(&rules().replace(from, to)), true).unwrap();
        let err = crate::verifier::verify(&module.wasm, &module.checks.unwrap().contracts, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains(label), "expected {label}, got {err}");
    }
}

#[test]
fn altered_reductions_are_rejected_both_before_and_after_wasm_lifting() {
    let source = source(rules());
    let mut declarations = crate::compile(&source, true)
        .unwrap()
        .checks
        .unwrap()
        .contracts;
    for replacement in [
        "sum = sum.wrapping_add(i);",
        "sum += count;",
        "sum += i + 1;",
    ] {
        let changed = source.replace("sum += i;", replacement);
        let error = crate::compile(&changed, true)
            .err()
            .expect("changed loop accepted");
        assert!(error.contains("finite loop bound"), "{error}");
        let actual = crate::compile_unverified(&changed).unwrap();
        // Use the matching source, so canonical-byte validation succeeds
        // and the lifted code has to face the same induction gate.
        declarations[0].typed = Some(changed);
        let error = crate::verifier::verify(&actual.wasm, &declarations, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("finite loop bound"), "{error}");
    }
}

#[test]
fn saved_induction_queries_replay_under_the_digest_of_the_actual_module() {
    use std::fs;
    let text = source(rules()).replace(
        "impl AllocContract {",
        "impl AllocContract { pub fn zero() -> u32 ensures { result == 0 } { 0 }",
    );
    let compiled = crate::compile(&text, true).unwrap();
    let checks = compiled.checks.unwrap();
    let hash = crate::verifier::digest(&compiled.wasm);
    let root = std::env::temp_dir().join(format!("range-proof-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    checks
        .verify_wasm(&compiled.wasm, Some(&root), None)
        .unwrap();
    let declarations = serde_json::from_slice::<Vec<crate::verifier::Contract>>(
        &fs::read(root.join("spec.json")).unwrap(),
    )
    .unwrap();
    let replay = root.join("replay");
    crate::verifier::verify(&compiled.wasm, &declarations, Some(&replay)).unwrap();

    for dir in [&root, &replay] {
        assert!(dir.join("sum.smt2").is_file());
        assert!(dir.join("zero.smt2").is_file());
        assert!(!dir.join("induction/zero").exists());
        let queries = dir.join("induction/sum");
        assert_eq!(fs::read_dir(&queries).unwrap().count(), 6);
        for name in [
            "base",
            "test",
            "checked_additions",
            "step",
            "overflow",
            "exit",
        ] {
            let text = fs::read_to_string(queries.join(format!("{name}.smt2"))).unwrap();
            assert!(text.starts_with(&format!(
                "; sum induction {name} counterexample, wasm sha256 {hash}\n"
            )));
            assert_eq!(text.matches("(check-sat)").count(), 1);
            let solver = Solver::new();
            solver.load_smtlib2(text).unwrap();
            assert_eq!(solver.get_assertions().len(), 1);
            assert_eq!(solver.check(), z3::SatResult::Unsat, "{name}");
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn only_checked_u32_reductions_receive_the_single_lane_adapter() {
    for kind in [DIRECT, FUSED] {
        let mut wide = program("u64", kind);
        let code = wide.methods[0].code.clone();
        lower_sums(&mut wide);
        assert!(wide.methods[0].sum_source.is_none());
        assert_eq!(wide.methods[0].code, code);

        let mut p = program("u32", kind);
        let source = p.methods[0].code.clone();
        lower_sums(&mut p);
        lower_sums(&mut p);
        let method = &p.methods[0];
        assert_eq!(method.sum_source.as_ref(), Some(&source));
        assert!(matches!(
            method.code.last(),
            Some(Step::Call(Call {
                op: Op::CheckedRangeSum,
                ..
            }))
        ));
        summary(&p, method).unwrap().unwrap();

        // A broken optimization must not be justified by proving the
        // original loop against an independently generated closed form.
        p.methods[0].code = prologue(&p.defs.functions["total"]);
        p.methods[0].code.push(Step::Get(0));
        let err = summary(&p, &p.methods[0]).err().unwrap();
        assert!(err.contains("overflow"), "{err}");

        p.methods[0].sum_source = Some(vec![]);
        let err = summary(&p, &p.methods[0]).err().unwrap();
        assert!(err.contains("missing original"), "{err}");
    }
}
