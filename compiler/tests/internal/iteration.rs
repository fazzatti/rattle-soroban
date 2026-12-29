//! Keep the structural obligations independent from the parser. These
//! mutations simulate a change to the compiler's loop lowering or lifter.
use super::*;

fn program() -> Program {
    crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub fn visit(xs: Vec<u32>)
    reads {}
    reads { for i in 0..xs.len() {} }
{
    for i in 0..xs.len() {}
}"#,
    )
    .unwrap()
}

#[test]
fn moving_the_loop_away_from_the_tail_invalidates_decomposition() {
    let mut p = program();
    p.methods[0].code.push(Step::Drop);
    assert!(units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .unwrap()
        .contains("terminal vector loop"));
}

#[test]
fn a_changed_increment_cannot_skip_every_other_item() {
    let mut p = program();
    let Some(Step::While(_, body)) = p.methods[0].code.last_mut() else {
        panic!()
    };
    let index = body.len() - 4;
    assert_eq!(body[index], Expr::literal(Ty::U32, 1).code[0]);
    body[index] = Expr::literal(Ty::U32, 2).code.remove(0);
    assert!(units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .unwrap()
        .contains("fixed index increment"));
}

#[test]
fn a_changed_exit_test_invalidates_the_range_proof() {
    let mut p = program();
    let Some(Step::While(test, _)) = p.methods[0].code.last_mut() else {
        panic!()
    };
    test.clear();
    assert!(units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .unwrap()
        .contains("terminal vector loop"));
}

#[test]
fn an_assignment_to_the_controller_is_rejected_even_inside_a_branch() {
    let mut p = program();
    let Some(Step::While(_, body)) = p.methods[0].code.last_mut() else {
        panic!()
    };
    body.insert(0, Step::If(vec![], vec![Step::Set(1)]));
    assert!(units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .unwrap()
        .contains("carry local state"));
}

#[test]
fn the_same_vector_argument_and_index_are_used_in_the_item_proof() {
    let p = program();
    let proof = units(&p, &exports(&p).collect::<Vec<_>>()).unwrap();
    assert_eq!(proof.len(), 2);
    assert_eq!(proof[0].item, None);
    assert_eq!(proof[1].item, Some("i"));
    assert!(proof[1]
        .method
        .code
        .windows(3)
        .any(|steps| { matches!(steps, [Step::Get(1), Step::Set(1), Step::Get(0)]) }));
}

fn iterator() -> Program {
    crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub fn visit(xs: Vec<u32>, other: Vec<u32>)
    reads {}
    reads { for i in 0..xs.len() {} }
{
    for value in xs.iter() {
        let copy = value;
        let _ = copy;
    }
}"#,
    )
    .unwrap()
}

fn body(method: &mut Method) -> &mut Code {
    let Some(Step::While(_, steps)) = method.code.last_mut() else {
        panic!("missing iterator")
    };
    steps
}

fn reject(change: impl FnOnce(&mut Method), expected: &str) {
    let mut p = iterator();
    change(&mut p.methods[0]);
    let error = units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .expect("accepted a changed iteration");
    assert!(error.contains(expected), "{error}");
}

#[test]
fn the_arbitrary_index_is_saved_before_the_iterator_reuses_its_slot() {
    let p = iterator();
    let proof = units(&p, &exports(&p).collect::<Vec<_>>()).unwrap();
    assert_eq!(proof.len(), 2);
    assert_eq!(proof[1].item, Some("i"));
    let code = &proof[1].method.code;
    // Two parameters, then snapshot, cursor, limit and value.
    assert_eq!(
        &code[6..11],
        &[
            Step::Get(2),
            Step::Set(3),
            Step::Get(0),
            Step::Set(2),
            Step::Get(2)
        ]
    );
    let Some(Step::While(_, original)) = p.methods[0].code.last() else {
        panic!("missing iterator")
    };
    assert!(code.ends_with(original));
}

#[test]
fn a_different_argument_snapshot_length_or_item_load_cannot_be_substituted() {
    const INVALID: &str = "terminal vector loop";
    reject(|m| m.iteration.as_mut().unwrap().collection = 2, INVALID);
    for (at, replacement) in [
        (0, Step::Get(1)),                             // argument check
        (6, Step::Get(1)),                             // same type but wrong input
        (7, Step::Drop),                               // no snapshot
        (8, Expr::literal(Ty::U32, 1).code.remove(0)), // start
        (9, Step::Set(1)),                             // cursor aliases input
        (10, Step::Get(1)),                            // length of another vector
        (11, Step::Drop),                              // missing vec_len
        (12, Step::Set(3)),                            // reused cursor
    ] {
        reject(|m| m.code[at] = replacement, INVALID);
    }
    for slot in 2..=5 {
        reject(|m| m.locals[slot] = Ty::Bool, INVALID);
    }
    for (at, replacement) in [
        (0, Step::Get(1)), // source of lookup
        (1, Step::Get(4)), // index
        (2, Step::Drop),   // missing vec_get
        (3, Step::Set(6)), // assignment to a different binding
    ] {
        reject(|m| body(m)[at] = replacement, INVALID);
    }
}

#[test]
fn the_item_cannot_overwrite_inputs_controls_or_its_initial_binding() {
    for slot in 0..=5 {
        reject(
            |m| body(m).insert(4, Step::Block(vec![Step::Set(slot)])),
            "carry local state",
        );
    }
    // The snapshot is private to the compiler-generated length and load.
    reject(|m| body(m).insert(4, Step::Get(2)), "carry local state");
}

#[test]
fn scratch_slots_must_be_written_on_every_path_before_being_read() {
    let check = |before: Code| {
        let mut defined = BTreeSet::new();
        independent(&before, 2, &(6..7), &mut defined)
            && independent(&[Step::Get(6)], 2, &(6..7), &mut defined)
    };
    let write = vec![Step::Get(0), Step::Set(6)];
    assert!(!check(vec![]));
    assert!(!check(vec![Step::If(write.clone(), vec![])]));
    assert!(!check(vec![Step::If(vec![], write.clone())]));
    assert!(!check(vec![Step::Bounded(vec![], write.clone(), 2)]));
    assert!(check(vec![Step::If(write.clone(), write)]));
}

// The parser and source names cannot justify either pass. Mutate the
// lowered instructions directly to challenge the structural proof.
fn delegation_case() -> Program {
    crate::soroban::build(
        r#"#![no_std]
        use soroban_sdk::{auth::{CustomAccountInterface, Context}, crypto::Hash,
            contract, contracterror, contractimpl, Env, Vec};
        #[contracterror] #[repr(u32)] enum Rejected { Empty=11, Unknown=22 }
        #[contract] struct Account;
        #[contractimpl] impl CustomAccountInterface for Account {
            type Signature = ();
            type Error = Rejected;
            fn __check_auth(e:Env, d:Hash<32>, s:(), c:Vec<Context>) -> Result<(), Self::Error>
                traps_if { e.custom_account().get_delegated_signers().is_empty() }
                authorizes { for i in 0..e.custom_account().get_delegated_signers().len() {
                    e.custom_account().delegate_auth(&e.custom_account().get_delegated_signers()[i])
                } }
            {
                let users = e.custom_account().get_delegated_signers();
                if users.is_empty() { return Err(Rejected::Empty); }
                for user in users.iter() {
                    if !e.storage().instance().has(&user) { return Err(Rejected::Unknown); }
                }
                for user in users.iter() { e.custom_account().delegate_auth(&user); }
                Ok(())
            }
        }"#,
    )
    .unwrap()
}

#[test]
fn both_passes_need_the_exact_snapshot_bound_lookup_and_increment() {
    let p = delegation_case();
    let m = &p.methods[0];
    let plan = m.iteration.as_ref().unwrap();
    let (entry, item) = split(&p, m, plan).unwrap();
    assert!(entry.code.iter().all(|s| !matches!(s, Step::While(..))));
    let forwarded = item.code.iter().filter(
        |s| matches!(s, Step::Call(Call {op: Op::Host(id), ..}) if id == "delegate_account_auth"),
    );
    assert_eq!(forwarded.count(), 1);
    let corrupt = |at: usize, edit: fn(&mut [Step], usize)| {
        let mut altered = m.clone();
        edit(&mut altered.code, at);
        assert!(split(&p, &altered, plan).is_err());
    };
    for (at, step) in m.code.iter().enumerate() {
        if !matches!(step, Step::While(..)) {
            continue;
        }
        corrupt(at, |code, k| code[k - 7] = Step::Get(0));
        corrupt(at, |code, k| code[k - 1] = Step::Drop);
        corrupt(at, |code, k| code[k] = Step::Drop);
        corrupt(at, |code, k| {
            if let Step::While(test, _) = &mut code[k] {
                test.swap(0, 1);
            }
        });
        corrupt(at, |code, k| {
            if let Step::While(_, steps) = &mut code[k] {
                steps[1] = Step::Get(0);
            }
        });
        corrupt(at, |code, k| {
            if let Step::While(_, steps) = &mut code[k] {
                let index = steps.len() - 4;
                steps[index] = Expr::literal(Ty::U32, 2).code.remove(0);
            }
        });
    }
}

#[test]
fn a_different_result_type_cannot_reuse_a_delegation_plan() {
    let mut p = delegation_case();
    let method = &p.methods[0];
    let plan = method.iteration.as_ref().unwrap();
    // Even if the final wrap and the signature agree, the summary
    // cannot skip a payload or treat an ordinary return as a rejection.
    for ret in [
        Ty::Void,
        Ty::Result(Box::new(Ty::U32), Box::new(Ty::Named("Rejected".into()))),
    ] {
        let mut changed = method.clone();
        p.defs.functions.get_mut(&changed.name).unwrap().ret = ret.clone();
        let Step::Call(wrap) = changed.code.last_mut().unwrap() else {
            panic!()
        };
        wrap.ret = ret;
        assert!(split(&p, &changed, plan).is_err());
    }
}

#[test]
fn early_rejection_and_the_ok_tail_are_structural_requirements() {
    let p = delegation_case();
    let m = &p.methods[0];
    let plan = m.iteration.as_ref().unwrap();
    let check = |change: fn(&mut Code)| {
        let mut changed = m.clone();
        change(&mut changed.code);
        assert!(split(&p, &changed, plan).is_err());
    };
    check(|code| {
        code[0] = Step::Get(1);
    });
    check(|code| {
        code.pop();
    });
    check(|code| {
        let branch = code
            .iter_mut()
            .find(|step| matches!(step, Step::If(..)))
            .unwrap();
        *branch = Step::Drop;
    });
    check(|code| {
        for step in code {
            if let Step::If(denied, _) = step {
                denied.clear();
            }
        }
    });
    check(|code| {
        for step in code {
            if let Step::While(_, body) = step {
                for s in body {
                    if matches!(
                        s,
                        Step::Call(Call {
                            op: Op::Storage(..),
                            ..
                        })
                    ) {
                        *s = Step::Drop;
                    }
                }
            }
        }
    });
}
