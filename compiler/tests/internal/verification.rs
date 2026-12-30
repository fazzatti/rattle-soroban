//! Reflexivity within the supported fragment, conservative decisions
//! outside it and independence of the two ledger snapshots.
use super::*;

fn program(source: &str) -> Program {
    crate::soroban::build(&format!("#![dialect(Rust)]\n#![soroban]\n{source}")).unwrap()
}

#[test]
fn a_body_that_happens_to_leave_the_balance_alone_is_not_a_frame() {
    let snapshot = |predicate: &str| {
        program(&format!(
            r#"
        #[persistent] static Book:Table<Address,u32>;
        #[contract] pub fn inspect(key:Address,live:bool) -> u32
            reads {{ Book[key] }} ensures {{ {predicate} }}
        {{ Book.get_or(key,0) }}
    "#
        ))
    };
    let frame = snapshot("Book[key] == old(Book[key])");
    let tautology = snapshot("Book[key] == Book[key]");
    let branch = snapshot("if live { Book[key] == old(Book[key]) } else { true }");
    let compare = |a, b| refines(a, b, "inspect").unwrap();
    assert!(compare(&frame, &frame));
    assert!(!compare(&frame, &tautology));
    assert!(!compare(&frame, &branch));
    assert!(compare(&branch, &frame));
}

#[test]
fn automatic_review_stops_at_partial_expressions_unmodeled_observers_and_compound_types() {
    for source in [
        "#[contract] pub fn read(s:Symbol) -> bool ensures { result } { true }",
        "#[contract] pub fn read(env:Env) -> u32 ensures { result == env.ledger().sequence() } {env.ledger().sequence()}",
        "#[view] fn valid(x:u32)->bool{x>0} #[contract] pub fn read(x:u32)->u32 ensures { valid(x) } {x}",
        "#[persistent] static Owner:Table<u32,Address>; #[contract] pub fn read(i:u32,a:Address) -> Address ensures { result == Owner[i] } {a}",
    ] {
        let p = program(source);
        assert!(!refines(&p,&p,"read").unwrap(),"{source}");
    }
}

#[test]
fn trial_errors_and_specification_failures_cannot_satisfy_a_rejection() {
    let p = program(
        r#"
        #[contracterror] #[repr(u32)] pub enum Error { Zero=7 }
        #[contract] pub struct Gate;
        #[contractimpl] impl Gate {
            pub fn echo(env:Env,x:u32)->u32
                rejects { x == 0 => Error::Zero }
            { assert_with_error!(&env, x>0, Error::Zero); x }
        }"#,
    );
    let method = p.methods.iter().find(|m| m.name == "echo").unwrap();
    let mut x = Execution::new(&p, method, None, None);
    let code = outcomes::contract_word(&Int::from(7));
    x.trial = Some(vec![]);
    x.record_failure(boolean(true), code.clone());
    x.trial = None;
    x.phase = Phase::Case;
    x.record_failure(boolean(true), code.clone());
    assert!(x.failures.is_empty());
    x.phase = Phase::Body;
    x.record_failure(boolean(true), code);
    assert_eq!(x.first_error(7).simplify().as_bool(), Some(true));
    let mut rule = method
        .rules
        .iter()
        .find(|r| r.kind == "rejects")
        .unwrap()
        .clone();
    rule.effects[0].op = Op::Assert;
    assert!(x
        .rejections(&rule, &mut vec![])
        .unwrap_err()
        .contains("concrete contract error"));
}

#[test]
fn an_incomplete_source_verdict_is_never_a_theorem() {
    let verdict = crate::prover::Verdict::Unproved("no theorem".to_string());
    assert_eq!(verdict.require().err().unwrap().to_string(), "no theorem");

    let theorem = crate::prover::Theorem {
        model_sha256: crate::verifier::digest(b"checked source"),
    };
    let verdict = crate::prover::Verdict::Proved(theorem);
    assert_eq!(
        verdict.require().unwrap().model_sha256,
        crate::verifier::digest(b"checked source")
    );
}

#[test]
fn an_explicit_success_domain_cannot_be_replaced_by_conditional_success() {
    let specified =
        program("#[contract] pub fn f(x:u32)->u32 requires {x>0} ensures {result==x} {x}");
    let conditional = program("#[contract] pub fn f(x:u32)->u32 ensures {result==x} {x}");
    assert!(!refines(&specified, &conditional, "f").unwrap());
    assert!(refines(&conditional, &specified, "f").is_ok_and(|kept| !kept));
    let all = program("#[contract] pub fn f(x:u32)->u32 requires {true} ensures {result==x} {x}");
    assert!(refines(&conditional, &all, "f").unwrap());
}
