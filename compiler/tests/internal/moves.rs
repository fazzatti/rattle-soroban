//! Exercise the alias proof on structured typed code including fragments
//! that source type checking would normally reject as uninitialized.
use super::*;
use Step::{Drop, Get, Set};

fn source() -> Program {
    crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn f(flag:bool,a:u32,b:u32)->u32 {a}",
    )
    .unwrap()
}

fn roundtrip(body: Code) -> Vec<Fold> {
    let mut program = source();
    let method = &mut program.methods[0];
    method.locals.resize(6, Ty::U32);
    // Retain every original check on the three argument words.
    method.code.truncate(9);
    method.code.extend(body);
    let expected = method.code.clone();
    let (bytes, layout) = encode(&program).unwrap();
    lift::decode(&mut program, &bytes).unwrap();
    assert_eq!(program.methods[0].code, expected);
    layout.sites[0]
        .iter()
        .filter_map(|site| match site.action {
            Action::Fold(f) => Some(f),
            _ => None,
        })
        .collect()
}

#[test]
fn a_stable_join_and_two_copies_restore_each_logical_slot() {
    let folds = roundtrip(vec![
        Get(0),
        Step::If(vec![Get(1)], vec![Get(2)]),
        Set(3),
        Get(3),
        Set(4),
        Get(4),
        Set(5),
        Get(3),
        Get(0),
        Step::If(vec![Get(4)], vec![Get(5)]),
        Step::Call(Call {
            op: Op::Arithmetic("wrapping_add".into()),
            args: vec![Ty::U32, Ty::U32],
            ret: Ty::U32,
        }),
    ]);
    assert!(matches!(
        folds.as_slice(),
        [
            Fold::Transfer {
                from: 3,
                helper: None,
                to: Some(4)
            },
            Fold::Transfer {
                from: 4,
                helper: None,
                to: Some(5)
            },
            Fold::Read { slot: 4, source: 3 },
            Fold::Read { slot: 5, source: 3 },
        ]
    ));
}

#[test]
fn only_the_exact_argument_check_permits_writeback_to_an_alias_source() {
    let copies = roundtrip(vec![
        Get(1),
        Set(3),
        Get(0),
        Step::If(vec![Get(2)], vec![Get(3)]),
    ]);
    assert!(matches!(
        copies.as_slice(),
        [
            Fold::Transfer {
                from: 1,
                helper: None,
                to: Some(3)
            },
            Fold::Read { slot: 3, source: 1 }
        ]
    ));
    let mut program = source();
    let method = &mut program.methods[0];
    method.locals.resize(4, Ty::U32);
    method.code = vec![Get(2), Set(3), Get(0), Step::If(vec![Get(1)], vec![Get(3)])];
    // A private parameter with no assignments is already initialized.
    let reads = Reads::new(method, 3, false, |_| None).unwrap();
    assert_eq!(reads.slots[3].source, Some(2));
    let check = Step::Call(Call {
        op: Op::Check,
        args: vec![Ty::U32],
        ret: Ty::U32,
    });
    method
        .code
        .splice(0..0, [Get(2), check, Set(2), Get(0), Drop]);
    // A conversion in an arbitrary position is not a compiler prologue.
    let reads = Reads::new(method, 3, true, |_| None).unwrap();
    assert_eq!(reads.slots[3].source, None);
}

#[test]
fn existing_stack_passes_and_short_local_indices_stay_compact() {
    let folds = roundtrip(vec![Get(2), Set(3), Get(3), Set(4), Get(4)]);
    assert!(matches!(
        folds.as_slice(),
        [.., Fold::Pass(2), Fold::Pass(3), Fold::Pass(4)]
    ));

    let mut program = source();
    let method = &mut program.methods[0];
    method.locals.resize(129, Ty::U32);
    method.code.truncate(9);
    method.code.extend([
        Get(0),
        Step::If(vec![Get(1)], vec![Get(2)]),
        Set(128),
        Get(128),
        Set(3),
        Get(0),
        Step::If(vec![Get(128)], vec![Get(3)]),
    ]);
    let reads = Reads::new(method, 3, true, |_| None).unwrap();
    assert_eq!(reads.slots[3].source, None);
}

#[test]
#[cfg(feature = "compiler")]
fn replay_checks_the_saved_word_even_after_the_original_changes() {
    let text = r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub fn save(flag:bool, a:u32, b:u32)->u32
        ensures { result == a } {
            let mut source = a;
            let first = source;
            let copy = first;
            if flag { source = b; }
            if source == b { copy } else { first }
        }"#;
    let good = crate::compile(text, true).unwrap();
    good.checks
        .unwrap()
        .verify_wasm(&good.wasm, None, None)
        .unwrap();
    let bad = crate::compile(&text.replace("result == a", "result == b"), true).unwrap();
    assert_eq!(bad.wasm, good.wasm);
    let error = bad
        .checks
        .unwrap()
        .verify_wasm(&good.wasm, None, None)
        .unwrap_err();
    assert!(error.to_string().contains("ensures"), "{error}");
}

#[test]
fn no_path_may_overwrite_the_original_or_use_an_incoming_slot() {
    for body in [
        // The source changes in one branch after the snapshot.
        vec![
            Get(1),
            Set(3),
            Get(0),
            Step::If(vec![Get(2), Set(1), Get(3)], vec![Get(1)]),
        ],
        // The destination has two definitions.
        vec![
            Get(1),
            Set(3),
            Get(0),
            Step::If(vec![Get(2), Set(3), Get(3)], vec![Get(3)]),
        ],
        // Neither a branch-only source nor a branch-only destination dominates the join.
        vec![
            Get(0),
            Step::If(vec![Get(1), Set(3), Get(1)], vec![Get(2)]),
            Drop,
            Get(3),
            Set(4),
            Get(4),
        ],
        vec![
            Get(0),
            Step::If(vec![Get(1), Set(3), Get(2)], vec![Get(1)]),
            Drop,
            Get(3),
        ],
        // A raw uninitialized local is not evidence of a typed source.
        vec![Get(3), Set(4), Get(4)],
        vec![Get(3), Drop, Get(1), Set(3), Get(3)],
        // A parameter cannot be a destination, even with the right type.
        vec![Get(1), Set(2), Get(2)],
    ] {
        let folds = roundtrip(body);
        assert!(!folds
            .iter()
            .any(|f| matches!(f, Fold::Transfer { to: Some(_), .. } | Fold::Read { .. })));
    }
}

#[test]
fn back_edges_distinguish_single_use_pairs_from_loop_carried_state() {
    for bounded in [false, true] {
        let repeat = |ops: Code| {
            if bounded {
                Step::Bounded(vec![Get(0)], ops, 3)
            } else {
                let mut body = Expr::literal(Ty::Bool, 0).code;
                body.push(Set(0));
                body.extend(ops);
                Step::While(vec![Get(0)], body)
            }
        };
        let once = roundtrip(vec![repeat(vec![Get(2), Set(3), Get(3)]), Drop, Get(1)]);
        assert!(once.iter().any(|f| matches!(f, Fold::Pass(3))));

        let shared = roundtrip(vec![Get(1), Set(3), repeat(vec![Get(3)]), Drop, Get(3)]);
        assert_eq!(
            shared
                .iter()
                .filter(|f| matches!(f, Fold::Read { slot: 3, source: 1 }))
                .count(),
            2
        );

        for body in [
            vec![
                repeat(vec![Get(3), Drop, Get(2), Set(3), Get(3)]),
                Drop,
                Get(1),
            ],
            vec![repeat(vec![Get(2), Set(3), Get(3)]), Drop, Get(3)],
            vec![
                repeat(vec![Get(2), Set(3), Get(1), Set(3), Get(3)]),
                Drop,
                Get(2),
            ],
            vec![
                Get(2),
                Set(3),
                repeat(vec![Get(1), Set(2), Get(3)]),
                Drop,
                Get(2),
            ],
        ] {
            let folds = roundtrip(body);
            assert!(!folds.iter().any(|f| matches!(
                f,
                Fold::Pass(3) | Fold::Transfer { to: Some(_), .. } | Fold::Read { .. }
            )));
        }
    }
}

#[test]
fn only_an_unread_constant_store_can_erase_both_instructions() {
    let literal = || Expr::literal(Ty::U32, 7).code.pop().unwrap();
    let folds = roundtrip(vec![
        literal(),
        Set(3),
        Get(0),
        Step::If(vec![literal(), Set(4), Get(4)], vec![Get(1)]),
    ]);
    assert!(matches!(
        folds.as_slice(),
        [Fold::Pop(2), Fold::Store { slot: 3, .. }, Fold::Pass(4)]
    ));
    let live = roundtrip(vec![
        Get(0),
        Step::If(vec![literal(), Set(4), Get(4)], vec![Get(1)]),
    ]);
    assert!(!live.iter().any(|f| matches!(f, Fold::Store { .. })));
}

fn identity() -> Step {
    Step::Call(Call {
        op: Op::Representation,
        args: vec![Ty::U32],
        ret: Ty::U32,
    })
}

#[test]
fn identity_replay_keeps_drop_self_assignment_and_both_aliases_at_one_offset() {
    let folds = roundtrip(vec![
        Get(1),
        identity(),
        Drop,
        Get(2),
        identity(),
        Set(2),
        Get(1),
        identity(),
        Set(3),
        Get(3),
        identity(),
        Set(4),
        Get(0),
        Step::If(vec![Get(3)], vec![Get(4)]),
    ]);
    assert!(matches!(
        folds.as_slice(),
        [
            Fold::Transfer {
                from: 1,
                helper: Some(_),
                to: None
            },
            Fold::Transfer {
                from: 2,
                helper: Some(_),
                to: Some(2)
            },
            Fold::Transfer {
                from: 1,
                helper: Some(_),
                to: Some(3)
            },
            Fold::Transfer {
                from: 3,
                helper: Some(_),
                to: Some(4)
            },
            Fold::Read { slot: 3, source: 1 },
            Fold::Read { slot: 4, source: 1 }
        ]
    ));
}

#[test]
fn a_join_forwarded_through_an_identity_still_has_a_live_source() {
    let folds = roundtrip(vec![
        Get(0),
        Step::If(vec![Get(1)], vec![Get(2)]),
        Set(3),
        Get(3),
        identity(),
        Set(4),
        Get(0),
        Step::If(vec![Get(4)], vec![Get(3)]),
    ]);
    assert!(matches!(
        folds.as_slice(),
        [
            Fold::Transfer {
                from: 3,
                helper: Some(_),
                to: Some(4)
            },
            Fold::Read { slot: 4, source: 3 }
        ]
    ));
}

#[test]
fn hidden_writes_or_nonidentity_checks_cannot_be_bypassed() {
    let check = || {
        Step::Call(Call {
            op: Op::Check,
            args: vec![Ty::U32],
            ret: Ty::U32,
        })
    };
    for code in [
        vec![Get(1), check(), Drop, Get(1), check(), Set(1), Get(2)],
        vec![
            Get(1),
            identity(),
            Set(3),
            Get(0),
            Step::If(vec![Get(2), Set(1), Get(3)], vec![Get(3)]),
        ],
        vec![
            Get(1),
            identity(),
            Set(3),
            Step::Bounded(vec![Get(0)], vec![Get(2), Set(1), Get(2)], 3),
            Drop,
            Get(3),
        ],
        vec![
            Get(1),
            identity(),
            Set(3),
            Get(0),
            Step::If(vec![Get(2), Set(3), Get(3)], vec![Get(3)]),
        ],
    ] {
        assert!(!roundtrip(code).iter().any(|f| matches!(
            f,
            Fold::Transfer {
                helper: Some(_),
                ..
            } | Fold::Read { .. }
        )));
    }
    // No future read can depend on this destination. The source is
    // mutable, so an alias would not otherwise be legal.
    let dead = roundtrip(vec![Get(1), identity(), Set(3), Get(2), Set(1), Get(1)]);
    assert!(dead.iter().any(|f| matches!(
        f,
        Fold::Transfer {
            from: 1,
            helper: Some(_),
            to: Some(3)
        }
    )));
}
