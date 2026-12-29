//! Direct tests exercise the recognizer and the proof of accepted
//! transitions on both typed source and decoded method bodies.
use super::*;

#[path = "../sdk_syntax/signed/fixture.rs"]
mod fixture;

fn visit(body: &str, mut check: impl FnMut(&mut Program)) {
    let source = format!(
        "#![dialect(Rust)]\n#![soroban]\nuse soroban_sdk::*;\n#[contract] pub struct Test;\n{body}"
    );
    let wasm = crate::compile_unverified(&source).unwrap().wasm;
    for decoded in [false, true] {
        let mut p = crate::soroban::build(&source).unwrap();
        if decoded {
            backend::decode(&mut p, &wasm).unwrap();
        }
        check(&mut p)
    }
}

fn auth(p: &Program) -> &Method {
    p.methods.iter().find(|m| m.name == "__check_auth").unwrap()
}

fn phases<'a>(p: &Program, m: &'a Method) -> Res<Vec<Unit<'a>>> {
    units(p, m, m.iteration.as_ref().unwrap())
}

fn block(code: &mut [Step]) -> &mut Code {
    code.iter_mut()
        .find_map(|s| match s {
            Step::Block(b) => Some(b),
            _ => None,
        })
        .unwrap()
}

fn cycle(code: &mut [Step]) -> &mut Code {
    code.iter_mut()
        .find_map(|s| match s {
            Step::While(_, body) => Some(body),
            _ => None,
        })
        .unwrap()
}

fn damage(m: &Method, changes: &[fn(&mut Method)], p: &Program) {
    for (i, change) in changes.iter().enumerate() {
        let mut damaged = m.clone();
        change(&mut damaged);
        assert!(phases(p, &damaged).is_err(), "accepted change {i}");
    }
}

fn corrupt_exit(code: &mut [Step]) -> bool {
    for step in code {
        match step {
            Step::Call(Call {
                op: Op::Failure,
                args,
                ..
            }) => {
                args[0] = Ty::Bool;
                return true;
            }
            Step::If(yes, no) => {
                if corrupt_exit(yes) || corrupt_exit(no) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

#[test]
fn local_exits_have_the_annotated_error_or_permitted_unit_type() {
    let error = Ty::Named("Rejected".into());
    let ret = Ty::Result(Box::new(Ty::Void), Box::new(error.clone()));
    assert!(!typed_exit(&success(&ret), &ret, false));
    assert!(!typed_exit(&success(&ret), &Ty::Void, true));
    assert!(!typed_exit(&Expr::literal(ret.clone(), 0).code, &ret, true));
    assert!(typed_exit(&success(&ret), &ret, true));
    let denied = Expr::call(Op::Failure, vec![Expr::literal(error, 8)], ret.clone()).code;
    assert!(typed_exit(&denied, &ret, false));
}

#[test]
fn missing_lexical_exits_and_forwarded_errors_are_rejected() {
    visit(&fixture::checked(), |p| {
        let m = auth(p);
        assert_eq!(phases(p, m).unwrap().len(), 2);
        damage(
            m,
            &[
                |m| m.iteration.as_mut().unwrap().collection = 2,
                |m| m.locals[3] = Ty::U32,
                |m| {
                    let at = m
                        .code
                        .iter()
                        .position(|s| matches!(s, Step::Block(_)))
                        .unwrap();
                    m.code[at] = Step::Drop;
                },
                |m| {
                    let body = block(&mut m.code);
                    body.insert(body.len() - 2, Step::Drop);
                },
                |m| block(block(&mut m.code)).clear(),
                |m| cycle(block(block(&mut m.code)))[0] = Step::Drop,
                |m| block(cycle(block(block(&mut m.code)))).clear(),
                |m| block(cycle(block(block(&mut m.code)))).insert(0, Step::Leave(1)),
                |m| block(cycle(block(block(&mut m.code)))).insert(0, Step::Get(8)),
                |m| block(cycle(block(block(&mut m.code)))).insert(0, Step::Set(5)),
                |m| assert!(corrupt_exit(block(cycle(block(block(&mut m.code)))))),
                |m| {
                    // A real conversion in the request must stay a
                    // conversion, even though both types use a byte handle.
                    let work = block(cycle(block(block(&mut m.code))));
                    let conversion = work
                        .iter_mut()
                        .find_map(|step| match step {
                            Step::Call(c)
                                if c.op == Op::Convert
                                    && c.args.as_slice() == [Ty::BytesN(32)]
                                    && c.ret == Ty::Bytes =>
                            {
                                Some(c)
                            }
                            _ => None,
                        })
                        .expect("the validation request converts its message to Bytes");
                    conversion.op = Op::Representation;
                },
                |m| swap_residual(&mut m.code),
            ],
            p,
        );
        p.defs.functions.get_mut("__check_auth").unwrap().args[0].1 = Ty::Bytes;
        assert!(phases(p, auth(p)).is_err());
    });
}

fn swap_residual(code: &mut [Step]) {
    // Exchange the extracted error for a new, type-correct code.
    for step in code {
        if let Step::If(_, stop) = step {
            if let [_, Step::Call(Call {
                op: Op::UnwrapError,
                ret,
                ..
            }), ..] = &stop[..]
            {
                stop.splice(0..2, Expr::literal(ret.clone(), 20).code);
                return;
            }
        }
    }
    panic!("missing ?")
}

#[test]
fn validation_cannot_hide_a_later_abort_behind_a_valid_single_item_witness() {
    visit(&fixture::checked(), |p| {
        let mut m = auth(p).clone();
        let work = block(cycle(block(block(&mut m.code))));
        // The first iteration still succeeds. Later credentials would
        // abort without the declared error or the expected host request.
        let first = equal(slot(5, Ty::U32), Expr::literal(Ty::U32, 0));
        let mut check = Expr::call(Op::Assert, vec![first], Ty::Void).code;
        check.push(Step::Drop);
        work.splice(0..0, check);
        let err = phases(p, &m).err().expect("accepted a hidden assertion");
        assert_eq!(err, INVALID);
    });
}

#[test]
fn policy_cannot_derive_full_authorization_from_the_completed_validation_cursor() {
    visit(&fixture::limits(), |p| {
        let mut m = auth(p).clone();
        // Replace n in n == signatures.len() with the previous loop's
        // terminal cursor. Both are u32, but that comparison is always true.
        let (at, total) = m
            .code
            .windows(4)
            .enumerate()
            .find_map(|(i, steps)| {
                let [Step::Get(count), Step::Get(1), Step::Call(len), Step::Call(eq)] = steps
                else {
                    return None;
                };
                (len.op == Op::Host("vec_len".into()) && eq.op == Op::Arithmetic("==".into()))
                    .then_some((i, *count))
            })
            .expect("full authorization check");
        assert_ne!(total, 5);
        assert_eq!(m.locals[total as usize], Ty::U32);
        assert_eq!(m.locals[5], Ty::U32);
        m.code[at] = Step::Get(5);
        let err = phases(p, &m).err().expect("accepted a stale cursor");
        assert!(err.contains("expected an immutable setup"), "{err}");
    });
}

#[test]
fn the_context_fold_cannot_swallow_a_rejection_or_reuse_stale_scratch() {
    visit(&fixture::limits(), |p| {
        let m = auth(p);
        let proof = phases(p, m).unwrap();
        assert_eq!(proof.len(), 3);
        assert_eq!(proof[2].item, Some("j"));
        assert_eq!(proof[2].induction.len(), 1);
        damage(
            m,
            &[
                |m| {
                    m.iteration.as_mut().unwrap().next.as_mut().unwrap().kind =
                        Traversal::Signatures
                },
                |m| {
                    m.iteration
                        .as_mut()
                        .unwrap()
                        .next
                        .as_mut()
                        .unwrap()
                        .collection = 1
                },
                |m| {
                    let at = m
                        .code
                        .iter()
                        .position(|s| matches!(s, Step::While(..)))
                        .unwrap();
                    m.code[at - 8] = Step::Drop;
                },
                |m| {
                    let at = m
                        .code
                        .iter()
                        .position(|s| matches!(s, Step::While(..)))
                        .unwrap();
                    m.code[at - 9] = Step::Drop;
                },
                |m| {
                    let at = m
                        .code
                        .iter()
                        .position(|s| matches!(s, Step::While(..)))
                        .unwrap();
                    // Substitute the credential list for the context snapshot.
                    m.code[at - 7] = Step::Get(1);
                },
                |m| {
                    let body = cycle(&mut m.code);
                    let at = body
                        .iter()
                        .position(|s| matches!(s, Step::Block(_)))
                        .unwrap();
                    body[at] = Step::Drop;
                },
                |m| swap_residual(cycle(&mut m.code)),
                |m| assert!(corrupt_exit(block(cycle(&mut m.code)))),
                |m| block(cycle(&mut m.code)).insert(0, Step::Leave(1)),
                |m| block(cycle(&mut m.code)).insert(0, Step::Get(6)),
                |m| block(cycle(&mut m.code)).insert(0, Step::Set(0)),
                |m| block(cycle(&mut m.code)).insert(0, Step::Invoke("external".into())),
                |m| {
                    let event = Expr::call(Op::Publish, vec![Expr::void(), Expr::void()], Ty::Void);
                    block(cycle(&mut m.code)).splice(0..0, event.code);
                },
            ],
            p,
        );
    });
}

#[test]
fn mutated_guest_inputs_fail_the_semantic_queries_in_both_passes() {
    for (from, to, phase, label) in [
        (
            "&current.sig",
            "&signatures.get_unchecked(0).sig",
            1,
            "validates",
        ),
        (
            "&digest.clone().into(), &current",
            "&current.key.clone().into(), &current",
            1,
            "validates",
        ),
        (
            "&Key::Member(current.key.clone())",
            "&Key::Member(signatures.get_unchecked(0).key)",
            1,
            "Iteration i",
        ),
        (
            "instance[Key::Member(signatures.get_unchecked(i).key)] } }",
            "instance[Key::Member(signatures.get_unchecked(0).key)] } }",
            1,
            "reads",
        ),
        ("Some(cap)\n", "Some(0i128)\n", 2, "ensures"),
        ("Some(balance)", "Some(1000i128)", 2, "ensures"),
        (
            "remaining.set(c.contract,left-spent);",
            "remaining.set(c.contract,left-spent); remaining.set(own.clone(),1);",
            2,
            "ensures",
        ),
        ("spent<0 || spent>left", "spent<0", 2, "ensures"),
        (
            "_=>return Err(Denied::Policy)",
            "_=>return Ok(())",
            2,
            "ensures",
        ),
    ] {
        let body = fixture::limits().replace(from, to);
        visit(&body, |p| {
            let proof = phases(p, auth(p)).unwrap();
            let unit = &proof[phase];
            let x = Execution::run(p, &unit.method, unit.item).unwrap();
            let err = x.prove("test", false, false).unwrap_err().to_string();
            assert!(
                err.contains(label)
                    || (label == "ensures"
                        && err.contains("Iteration j")
                        && err.contains("undefined specification expression")),
                "{from}: {err}"
            );
        });
    }
}
