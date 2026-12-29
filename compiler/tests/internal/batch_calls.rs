//! Mutate the lowering directly. A parser restriction alone cannot
//! protect the replay of a concrete module against a broken back edge.
use super::*;

const SOURCE: &str = include_str!("../fixtures/batch_calls.rt");

#[test]
fn a_scan_requires_proof_for_each_pair_of_distinct_input_positions() {
    let p = build(SOURCE).unwrap();
    let m = &p.methods[0];
    assert_eq!(m.name, "dispatch");
    let (text, _) = proof::model(&p, None).unwrap();
    assert!(text.contains("each_frame_dispatch"), "{text}");
}

fn outer(code: &mut [Step]) -> &mut Code {
    let Some(Step::While(_, body)) = code.last_mut() else {
        panic!()
    };
    body
}

fn block(code: &mut [Step]) -> &mut Code {
    code.iter_mut()
        .find_map(|s| match s {
            Step::Block(body) => Some(body),
            _ => None,
        })
        .unwrap()
}

fn scan(code: &mut [Step]) -> &mut Code {
    block(outer(code))
}

fn inner(code: &mut [Step]) -> &mut Code {
    outer(scan(code))
}

fn candidate(code: &mut [Step]) -> &mut Code {
    block(inner(code))
}

fn accepted(code: &mut [Step]) -> &mut Code {
    fn last_yes(code: &mut [Step]) -> &mut Code {
        code.iter_mut()
            .rev()
            .find_map(|s| match s {
                Step::If(yes, _) => Some(yes),
                _ => None,
            })
            .unwrap()
    }
    last_yes(last_yes(candidate(code)))
}

fn reject(changes: &[fn(&mut Method)]) {
    let wasm = crate::compile_unverified(SOURCE).unwrap().wasm;
    for decoded in [false, true] {
        let mut p = build(SOURCE).unwrap();
        if decoded {
            backend::decode(&mut p, &wasm).unwrap();
        }
        let original = p.methods[0].clone();
        proof::model(&p, None).unwrap();
        for (n, corrupt) in changes.iter().enumerate() {
            let m = &mut p.methods[0];
            *m = original.clone();
            corrupt(m);
            assert!(
                proof::model(&p, None).is_err(),
                "accepted mutation {n}, decoded={decoded}"
            );
        }
    }
}

#[test]
fn lifting_or_lowering_must_preserve_the_outer_snapshot_and_inner_restart() {
    reject(&[
        |m| m.iteration.as_mut().unwrap().collection = 0,
        |m| m.iteration.as_mut().unwrap().collection = 2,
        |m| m.locals[3] = Ty::U32,
        |m| m.code[0] = Step::Drop,
        |m| {
            // Preserve every parameter guard and the address type, but
            // route the whole batch back to this contract instead of desk.
            let pos = m
                .code
                .windows(4)
                .position(|steps| {
                    matches!(
                        steps,
                        [Step::Get(2), Step::Set(3), Step::Get(0), Step::Set(4)]
                    )
                })
                .expect("capture offers and desk");
            m.code[pos + 2] = Step::Call(Call {
                op: Op::Host("get_current_contract_address".into()),
                args: vec![],
                ret: Ty::Address,
            });
        },
        |m| m.code.push(Step::Drop),
        |m| outer(&mut m.code)[0] = Step::Drop,
        |m| outer(&mut m.code)[4] = Expr::literal(Ty::U32, 1).code.remove(0),
        |m| {
            let code = outer(&mut m.code);
            let n = code
                .iter()
                .position(|s| matches!(s, Step::Block(_)))
                .unwrap();
            code[n] = Step::Drop;
        },
        |m| scan(&mut m.code).push(Step::Drop),
        |m| {
            let Step::While(test, _) = &mut scan(&mut m.code)[0] else {
                panic!()
            };
            test.clear();
        },
        |m| inner(&mut m.code)[0] = Step::Drop,
        |m| inner(&mut m.code)[3] = Expr::literal(Ty::U32, 0).code.remove(0),
        |m| candidate(&mut m.code)[1] = Expr::literal(Ty::U32, 0).code.remove(0),
    ]);
}

#[test]
fn the_body_cannot_reuse_stale_locals_or_replace_the_deletion_with_a_guess() {
    reject(&[
        |m| candidate(&mut m.code).insert(5, Step::Set(u32::MAX)), // outside locals
        |m| {
            // A candidate-local assertion would add an unmodelled abort.
            let mut check = Expr::call(Op::Assert, vec![Expr::literal(Ty::Bool, 1)], Ty::Void).code;
            check.push(Step::Drop);
            candidate(&mut m.code).splice(5..5, check);
        },
        |m| candidate(&mut m.code).insert(5, Step::Get(2)), // original offers
        |m| candidate(&mut m.code).insert(5, Step::Get(12)), // stale response
        |m| candidate(&mut m.code).insert(5, Step::Set(9)), // attempt to reset the cursor
        |m| accepted(&mut m.code).insert(0, Step::Block(vec![])),
        |m| accepted(&mut m.code)[0] = Expr::literal(Ty::U32, 0).code.remove(0),
        |m| {
            let body = accepted(&mut m.code);
            let pos = body
                .iter()
                .position(|s| matches!(s, Step::Leave(1)))
                .unwrap();
            body[pos] = Step::Leave(0);
        },
        |m| {
            let body = accepted(&mut m.code);
            let start = body
                .iter()
                .position(|s| matches!(s, Step::If(_, _)))
                .unwrap();
            let Step::If(t, f) = &mut body[start] else {
                panic!()
            };
            std::mem::swap(t, f);
        },
        |m| {
            let body = accepted(&mut m.code);
            let start = body
                .iter()
                .position(|s| matches!(s, Step::Leave(1)))
                .unwrap();
            body.drain(..start - 1);
        },
        |m| {
            let body = accepted(&mut m.code);
            let Step::If(_, no) = body.iter_mut().find(|s| matches!(s, Step::If(..))).unwrap()
            else {
                panic!()
            };
            no.push(Step::Leave(1));
        },
    ]);
}
