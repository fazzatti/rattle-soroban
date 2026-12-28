//! Controls for the checked lazy zip traversal. Service replies are opaque.
use super::*;

const EXAMPLE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracterror,contracttype,Env,Vec,crypto::bn254::{Bn254Fr,Bn254G1Affine}};
#[contracttype] pub struct Input { pub next: Vec<Bn254G1Affine> }
#[contracterror] #[repr(u32)] pub enum Problem { Length = 0 }
#[contract] pub struct Fold;
#[contractimpl]
impl Fold {
    pub fn run(env:Env, input:Input, xs:Vec<Bn254Fr>)->Result<Bn254G1Affine, Problem>
        reads {}
        traps_if { (xs.len() as u64) + 1u64 != (input.next.len() as u64) }
        ensures { xs.len() < input.next.len() }
    {
        if xs.len()+1!=input.next.len(){return Err(Problem::Length);}
        let service=env.crypto().bn254();
        let mut current=input.next.get(0).unwrap();
        for (item,value) in xs.iter().zip(input.next.iter().skip(1)) {
            let reply=service.g1_mul(&value,&item);
            current=service.g1_add(&current,&reply);
        }
        Ok(current)
    }
}
"#;

fn program() -> Program {
    crate::soroban::build(EXAMPLE).unwrap()
}

#[test]
fn one_proof_handles_both_typed_sdk_services() {
    for source in [
        EXAMPLE.to_owned(),
        EXAMPLE
            .replace("bn254", "bls12_381")
            .replace("Bn254", "Bls12381"),
    ] {
        let p = crate::soroban::build(&source).unwrap();
        let m = &p.methods[0];
        assert!(fold::recognize(&p, m).is_none());
        let zip = recognize(&p, m).expect("missing zip shape");
        assert_eq!(zip.induction(&p, m).unwrap().len(), 6);
        let plain = crate::compile_unverified(&source).unwrap();
        let compiled = crate::compile(&source, true).unwrap();
        assert_eq!(plain.wasm, compiled.wasm);
        crate::verifier::verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None).unwrap();
    }
}

fn reject(change: impl FnOnce(&mut Method, usize, u32)) {
    let mut p = program();
    let plan = recognize(&p, &p.methods[0]).unwrap();
    let (at, base) = (plan.at, plan.base);
    change(&mut p.methods[0], at, base);
    assert!(recognize(&p, &p.methods[0]).is_none());
}

fn parts(m: &mut Method, at: usize) -> (&mut Code, &mut Code) {
    let Step::Block(inner) = &mut m.code[at] else {
        panic!()
    };
    let Step::While(test, body) = &mut inner[0] else {
        panic!()
    };
    (test, body)
}

#[test]
fn the_accepted_snapshots_controls_and_control_exits_are_exact() {
    reject(|m, at, _| m.code[at - 25] = Step::Drop);
    reject(|m, at, _| m.code[at - 24] = lit(Ty::U32, 0));
    reject(|m, at, _| m.code[at - 19] = Step::Get(0));
    reject(|m, at, _| m.code[at - 4] = lit(Ty::U32, 2));
    reject(|m, at, _| m.code[at - 2] = lit(Ty::Bool, 1));
    reject(|m, at, _| m.code[at + 1] = Step::Return);
    reject(|m, at, _| m.code[at] = Step::Block(vec![Step::Drop]));
    reject(|m, at, _| m.code.insert(at - 25, Step::Set(1)));
    reject(|m, at, _| m.code.insert(at - 25, Step::Invoke("helper".into())));
    reject(|m, at, b| m.code.insert(at + 2, Step::Get(b + SKIP)));
    reject(|m, at, _| {
        let second = m.locals.len() as u32 - 1;
        m.code.insert(at + 2, Step::Get(second));
    });
    reject(|m, _, _| {
        let tail = m.locals.len();
        m.locals.swap(tail - 2, tail - 1);
    });
    reject(|m, at, b| parts(m, at).0[0] = Step::Get(b + J));
    reject(|m, at, _| {
        let Step::Block(items) = &mut parts(m, at).1[0] else {
            panic!()
        };
        let Step::If(_, exit) = &mut items[10] else {
            panic!()
        };
        exit[1] = Step::Leave(0);
    });
    reject(|m, _, b| m.locals[(b + READY) as usize] = Ty::U32);
    reject(|m, at, _| {
        let Step::Block(items) = &mut parts(m, at).1[0] else {
            panic!()
        };
        items.swap(24, 25);
    });
    let mut p = program();
    let sig = p.defs.functions.get_mut("run").unwrap();
    sig.args[1].1 = Ty::Vec(Box::new(Ty::U32));
    let prologue = prologue(sig);
    p.methods[0].code[..prologue.len()].clone_from_slice(&prologue);
    assert!(recognize(&p, &p.methods[0]).is_none());
}

fn change_pull_limit(body: &mut [Step]) {
    let Step::Block(items) = &mut body[0] else {
        panic!()
    };
    let Step::If(_, next) = &mut items[7] else {
        panic!()
    };
    let Step::Block(pull) = &mut next[2] else {
        panic!()
    };
    let Step::While(test, step) = &pull[0] else {
        panic!()
    };
    pull[0] = Step::Bounded(test.clone(), step.clone(), 1);
}

#[test]
fn a_single_inner_pass_loses_the_first_pair_and_fails_the_final_guard() {
    let p = program();
    let m = &p.methods[0];
    let mut zip = recognize(&p, m).unwrap();
    let mut body = zip.body.clone();
    change_pull_limit(&mut body);
    zip.body = &body;
    let error = zip.induction(&p, m).unwrap_err();
    assert!(error.contains("zip_pull"), "{error}");
}

#[test]
fn independently_check_length_cursor_and_pair_correspondence() {
    let src = EXAMPLE.replace("xs.len()+1", "xs.len()+2");
    let err = crate::compile(&src, true).err().unwrap();
    assert!(err.contains("zip_base"), "{err}");
    for label in [
        "zip_test",
        "zip_step",
        "zip_items",
        "missing zip item block",
        "missing SDK updates",
    ] {
        let p = program();
        let m = &p.methods[0];
        let mut plan = recognize(&p, m).unwrap();
        let mut body = plan.body.clone();
        let mut test = plan.test.clone();
        match label {
            "zip_test" => test[2] = arithmetic("<=", Ty::Bool),
            "zip_step" => body[3] = lit(Ty::U32, 0),
            "zip_items" => {
                let Step::Block(items) = &mut body[0] else {
                    panic!()
                };
                items[13] = Step::Get(plan.base + ACC);
            }
            "missing SDK updates" => body[0] = Step::Block(vec![]),
            _ => body[0] = Step::Drop,
        }
        plan.test = &test;
        plan.body = &body;
        let err = plan.induction(&p, m).unwrap_err();
        assert!(err.contains(label), "{label}: {err}");
    }
}

#[test]
fn a_loop_cannot_reuse_another_loops_validation() {
    let p = program();
    let m = &p.methods[0];
    let plan = recognize(&p, m).unwrap();
    let mut x = Execution::new(&p, m, None, None);
    let mut frame = Frame {
        locals: vec![],
        live: boolean(true),
        returned: vec![],
        departures: vec![],
    };
    assert!(plan.resume(&mut x, &mut frame, plan.step).is_err());
}

fn status_source() -> String {
    EXAMPLE
        .replace(
            "Bn254Fr,Bn254G1Affine",
            "Bn254Fr,Bn254G1Affine,Bn254G2Affine",
        )
        .replace(
            "Vec<Bn254G1Affine> }",
            "Vec<Bn254G1Affine>, pub tail: Vec<Bn254G2Affine> }",
        )
        .replace("Result<Bn254G1Affine, Problem>", "Result<bool, Problem>")
        .replace(
            "Ok(current)",
            "let answer=service.pairing_check(soroban_sdk::vec![&env,current],input.tail); Ok(answer)",
        )
}

#[test]
fn both_opaque_boolean_replies_and_an_abort_remain_possible() {
    let src = status_source();
    for (rule, label) in [
        ("ensures { result.unwrap() }", "ensures"),
        ("ensures { !result.unwrap() }", "ensures"),
        (
            "requires { xs.len() == 0 && input.next.len() == 1 }",
            "preconditions",
        ),
        (
            "requires { xs.len() == 1 && input.next.len() == 2 }",
            "preconditions",
        ),
    ] {
        let src = src.replace("reads {}", rule);
        let guest = crate::compile(&src, true).unwrap();
        let err = crate::verifier::verify(&guest.wasm, &guest.checks.unwrap().contracts, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains(label), "{rule}: {err}");
    }
}

#[test]
fn successful_results_must_forward_the_final_sdk_response() {
    let src = status_source();
    let p = crate::soroban::build(&src).unwrap();
    let proof = units(&p, &[&p.methods[0]]).unwrap();
    assert_eq!(proof[0].induction.last().unwrap().0, "zip_reply");
    let mut contracts = crate::compile(&src, true)
        .unwrap()
        .checks
        .unwrap()
        .contracts;
    for tail in [
        "Ok(!answer)",
        "Ok(false)",
        "Ok(true)",
        "if answer {Ok(true)}else{Ok(true)}",
    ] {
        let changed = src.replace("Ok(answer)", tail);
        let expected = if tail.starts_with("Ok") {
            "could not prove loop induction zip_reply"
        } else {
            "zip_reply requires"
        };
        let error = crate::compile(&changed, true)
            .err()
            .expect("accepted a changed status");
        assert!(error.contains(expected), "{tail}: {error}");
        let plain = crate::compile_unverified(&changed).unwrap();
        contracts[0].typed = Some(changed);
        let error = crate::verifier::verify(&plain.wasm, &contracts, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{tail}: {error}");
    }
}

#[test]
fn the_reply_probe_requires_one_wrapped_result_on_the_stack() {
    let p = crate::soroban::build(&status_source()).unwrap();
    let m = &p.methods[0];
    let zip = recognize(&p, m).unwrap();
    let mut extra = m.clone();
    extra.code.push(lit(Ty::Bool, 1));
    assert!(zip.reply(&p, &extra).is_err());
    let mut missing = m.clone();
    missing.code.pop();
    assert!(zip.reply(&p, &missing).is_err());
    let mut no_call = m.clone();
    no_call.code.truncate(zip.at + 2);
    no_call.code.push(lit(Ty::Bool, 0));
    no_call.code.push(m.code.last().unwrap().clone());
    assert!(zip.reply(&p, &no_call).is_err());
    let mut two_calls = m.clone();
    let suffix = &m.code[zip.at + 2..];
    two_calls.code.push(Step::Drop);
    two_calls.code.extend_from_slice(suffix);
    let err = zip.reply(&p, &two_calls).unwrap_err();
    assert!(err.contains("one straight-line SDK status"), "{err}");
}

#[test]
fn an_early_success_cannot_bypass_the_status_check() {
    let p = crate::soroban::build(&status_source()).unwrap();
    let m = &p.methods[0];
    let zip = recognize(&p, m).unwrap();
    let mut changed = m.clone();
    let ret = p.defs.functions["run"].ret.clone();
    let guard = changed
        .code
        .iter_mut()
        .find(|s| matches!(s, Step::If(..)))
        .unwrap();
    let Step::If(yes, _) = guard else { panic!() };
    *yes = vec![
        lit(Ty::Bool, 1),
        call(Op::Wrap, vec![Ty::Bool], ret),
        Step::Return,
    ];
    let error = zip.induction(&p, &changed).unwrap_err();
    assert!(error.contains("zip_base"), "{error}");
}

#[test]
fn mismatched_service_arguments_and_pulls_fail_in_both_passes() {
    let mut declarations = crate::compile(EXAMPLE, true)
        .unwrap()
        .checks
        .unwrap()
        .contracts;
    for (old, replacement, reason) in [
        ("skip(1)", "skip(2)", "finite loop bound"),
        ("&current,&reply", "&reply,&current", "finite loop bound"),
        ("xs.len()+1", "xs.len()+2", "zip_base"),
    ] {
        let src = EXAMPLE.replace(old, replacement);
        let error = crate::compile(&src, true)
            .err()
            .expect("accepted a changed zip");
        assert!(error.contains(reason), "{old}: {error}");
        let changed = crate::compile_unverified(&src).unwrap();
        declarations[0].typed = Some(src);
        let error = crate::verifier::verify(&changed.wasm, &declarations, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains(reason), "{old}: {error}");
    }
}

#[test]
fn induction_distinguishes_a_raw_word_from_a_typed_item_at_the_same_index() {
    let items = Value::atom(Ty::Vec(Box::new(Ty::Val)), Int::new_const("argument"));
    let i = Value::atom(Ty::U32, Int::new_const("index"));
    let (always, actual) = vector_read(&items, &i, &Ty::Val);
    let raw = collections::at(&items, &i, &Ty::Val);
    let (typed, number) = vector_read(&items, &i, &Ty::U32);
    let solver = z3::Solver::new();
    let valid = function("accepts_U32", std::slice::from_ref(&raw)).ne(0);
    let value = function("unbox_U32", std::slice::from_ref(&raw));
    for possible in [valid.clone(), valid.not()] {
        assert_eq!(solver.check_assumptions(&[possible]), z3::SatResult::Sat);
    }
    let holds = all(&[
        always,
        actual.eq(&raw),
        typed.eq(valid),
        number.raw.eq(value),
    ]);
    assert_eq!(
        solver.check_assumptions(&[holds.not()]),
        z3::SatResult::Unsat
    );
}
