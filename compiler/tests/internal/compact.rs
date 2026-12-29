//! Test the physical layout without assuming that the logical IDs of
//! equal words or equally shaped functions are interchangeable.
use super::*;
use I::{Call as Invoke, I64Add, I64Const as K, LocalGet as G};

fn adapter(ops: Vec<I<'static>>) -> Adapter {
    Adapter {
        ops,
        ..Adapter::default()
    }
}

fn forwarded(target: u32) -> Adapter {
    Adapter {
        checks: vec![(1, target)],
        ..adapter(vec![G(0), Invoke(target)])
    }
}

fn primitive(n: usize, key: i32) -> Helper {
    Helper::Typed(Call {
        op: Op::Literal(key.to_string()),
        args: vec![Ty::Val; n],
        ret: Ty::Val,
    })
}

#[test]
fn only_exact_no_local_operands_may_disappear() {
    for (argc, ops) in [
        (1, vec![G(1)]),
        (1, vec![K(0)]),
        (2, vec![G(0)]),
        (2, vec![G(1), G(0), Invoke(0)]),
        (2, vec![G(0), G(0), Invoke(0)]),
        (2, vec![G(0), Invoke(0)]),
        (2, vec![G(0), G(1), Invoke(0), I::Drop, K(2)]),
    ] {
        assert!(adapter(ops).shortcut(argc, 1).is_none());
    }
    let mut copy = adapter(vec![G(0)]);
    copy.locals = 1;
    assert!(copy.shortcut(1, 1).is_none());
    let mut dynamic = adapter(vec![K(0)]);
    dynamic.dynamic.push(0);
    assert!(dynamic.shortcut(0, 1).is_none());
    for value in [i64::MIN, -65, -64, 63, 64, i64::MAX] {
        let a = adapter(vec![K(value)]);
        assert!(a.shortcut(0, 1).is_some());
        assert_eq!(a.shortcut(0, 500).is_some(), (-64..64).contains(&value));
    }
}

#[test]
fn transitive_forwarders_and_imports_have_separate_namespaces() {
    let mut layout = Layout {
        imports: 1,
        ..Layout::default()
    };
    for id in 0..6 {
        layout.intern(primitive(1, id));
    }
    let set = [
        adapter(vec![G(0)]),
        forwarded(0),
        forwarded(1),
        adapter(vec![G(0), Invoke(0)]),
        forwarded(3),
        forwarded(4),
    ];
    assert!(layout.compact(&set, 0).unwrap().is_empty());
    assert_eq!(&layout.bindings[..3], &[Binding::Identity; 3]);
    assert_eq!(&layout.bindings[3..], &[Binding::Call(0); 3]);
    let cyclic = [Route::Via(1), Route::Via(2), Route::Via(1)];
    assert!(resolve(&cyclic, 0).unwrap_err().contains("cycle"));
}

#[test]
fn sharing_reaches_the_callers_and_requires_the_same_arity() {
    let mut layout = Layout {
        imports: 2,
        ..Layout::default()
    };
    for (id, n) in [1, 1, 2, 1, 1].into_iter().enumerate() {
        layout.intern(primitive(n, id as i32));
    }
    let leaf = || adapter(vec![G(0), G(0), I64Add]);
    let caller = |i| {
        let mut a = forwarded(i);
        a.ops.extend([K(2), I64Add]);
        a
    };
    let set = [leaf(), leaf(), leaf(), caller(0), caller(1)];
    let bodies = layout.compact(&set, 0).unwrap();
    assert_eq!(bodies.len(), 3);
    assert_eq!(layout.retained, [0, 2, 3]);
    assert_eq!(layout.bindings, [2, 2, 3, 4, 4].map(Binding::Call));
    assert_eq!(layout.method(4), 9);
}

#[test]
fn immediate_and_no_code_sites_distinguish_logical_types_in_both_branches() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn empty() {}
#[contract] pub fn none() -> Option<u32> { None }
#[contract] pub fn check(first:bool,x:Val,y:Val)->Option<Val> {
    Some(if first { x } else { y })
}"#,
    )
    .unwrap();
    let expected = p.methods.clone();
    let (wasm, layout) = encode(&p).unwrap();
    assert!(
        layout
            .bindings
            .iter()
            .filter(|v| **v == Binding::Constant(2))
            .count()
            >= 2
    );
    assert!(layout.bindings.contains(&Binding::Identity));
    decode(&mut p, &wasm).unwrap();
    for (got, want) in p.methods.iter().zip(expected) {
        assert_eq!(got.code, want.code);
    }
}

#[test]
fn shrinking_private_temporaries_keeps_reads_writes_and_relocations() {
    use I::{Drop, LocalSet as S, LocalTee as T};
    let mut body = Adapter {
        locals: 5,
        ops: vec![
            G(0),
            T(0),
            S(1),
            G(1),
            S(2),
            K(0),
            S(3),
            Invoke(2),
            T(4),
            Invoke(9),
            S(5),
            G(3),
            Invoke(2),
            G(5),
            K(0),
        ],
        checks: vec![(7, 2), (12, 2)],
        dynamic: vec![5, 14],
    };
    body.trim(1);
    assert_eq!(body.locals, 2);
    assert_eq!(body.checks, [(5, 2), (9, 2)]);
    assert_eq!(body.dynamic, [3, 11]);
    assert!(matches!(
        &*body.ops,
        [
            G(0),
            T(0),
            Drop,
            K(0),
            S(1),
            Invoke(2),
            Invoke(9),
            S(2),
            G(1),
            Invoke(2),
            G(2),
            K(0),
        ]
    ));
}

#[test]
fn a_read_in_another_branch_prevents_eliminating_the_local() {
    use I::{LocalSet as S, LocalTee as T};
    let mut body = Adapter {
        locals: 1,
        ops: vec![
            K(1),
            S(1),
            G(1),
            I::I64Eqz,
            I::If(Block::Empty),
            G(0),
            S(1),
            I::End,
            G(1),
            T(1),
        ],
        ..Adapter::default()
    };
    body.trim(1);
    assert_eq!(body.locals, 1);
    assert!(matches!(body.ops[1], S(1)));
    assert!(matches!(body.ops[2], G(1)));
    assert!(matches!(body.ops.last().unwrap(), T(1)));
}

#[test]
fn equal_words_share_only_an_already_needed_constant_body() {
    let word = 0x7fff_0000_0005;
    // A word here costs eight encoded bytes. The second helper
    // contributes one use, so five uses of the first are still at
    // the 24-byte growth limit. A sixth needs a shared body.
    for (total, shared) in [(3, false), (4, false), (5, false), (6, true)] {
        let mut layout = Layout::default();
        for _ in 0..total {
            layout.intern(primitive(0, 1));
        }
        layout.intern(primitive(0, 2));
        let adapters = [adapter(vec![K(word)]), adapter(vec![K(word)])];
        let bodies = layout.compact(&adapters, 0).unwrap();
        assert_eq!(bodies.len(), u32::from(shared));
        let binding = if shared {
            Binding::Call(0)
        } else {
            Binding::Constant(word)
        };
        assert_eq!(layout.bindings, [binding; 2]);
    }
}

#[test]
fn an_ordinary_read_in_another_method_still_needs_its_width_check() {
    let guest = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Env,Error,FromVal,TryIntoVal,Val};
#[contract] pub struct Header;
#[contractimpl] impl Header {
    pub fn probe(e:Env,v:Val)->u32 reads {} {
        let result:Result<[u8;4],Error>=v.try_into_val(&e);
        match result {
            Ok(bytes)=>u32::from_be_bytes(bytes),
            Err(err)=>err.get_code()
        }
    }
    ORDINARY
}"#;
    for ordinary in [true, false] {
        let second = if ordinary {
            r#"pub fn require(e:Env,v:Val)->u32 reads {} {
                let header = <[u8;4]>::from_val(&e,&v);
                u32::from_be_bytes(header)
            }"#
        } else {
            ""
        };
        let mut program = crate::soroban::build(&guest.replace("ORDINARY", second)).unwrap();
        let expected = program.methods.clone();
        let (wasm, layout) = encode(&program).unwrap();
        let read = Helper::Typed(Call {
            op: Op::Convert,
            args: vec![Ty::Val],
            ret: Ty::BytesN(4),
        });
        let id = layout.helpers.iter().position(|h| h == &read).unwrap();
        assert_eq!(layout.accepted.get(&id), Some(&1));
        assert_eq!(layout.uses[id], 1 + usize::from(ordinary));
        assert_eq!(layout.bindings[id] == Binding::Identity, !ordinary);
        decode(&mut program, &wasm).unwrap();
        for (got, want) in program.methods.iter().zip(expected) {
            assert_eq!(got.code, want.code);
        }
    }
}

#[test]
fn a_successful_probe_applies_only_to_the_same_immediate_typed_read() {
    let space = linear::Space::default();
    let guard = |ty| {
        vec![
            Step::Get(1),
            Step::Call(Call {
                op: Op::Accepts(ty),
                args: vec![Ty::Val],
                ret: Ty::Bool,
            }),
        ]
    };
    let read = |ty| Call {
        op: Op::Convert,
        args: vec![Ty::Val],
        ret: ty,
    };
    let ty = Ty::Option(Box::new(Ty::BytesN(4)));
    let mut layout = Layout::default();
    let id = layout.intern(Helper::Typed(read(ty.clone()))) as usize;
    let probe = guard(ty.clone());
    let yes = vec![Step::Get(1), Step::Call(read(ty.clone()))];
    layout.accepted_read(&probe, &[Step::Get(0), yes[1].clone()], &space);
    layout.accepted_read(&guard(Ty::Option(Box::new(Ty::BytesN(5)))), &yes, &space);
    layout.accepted_read(
        &probe,
        &[Step::Set(1), yes[0].clone(), yes[1].clone()],
        &space,
    );
    layout.accepted_read(
        &probe,
        &[
            Step::Get(1),
            Step::Call(Call {
                op: Op::Check,
                ..read(ty)
            }),
        ],
        &space,
    );
    let aggregate = Ty::Vec(Box::new(Ty::U32));
    layout.intern(Helper::Typed(read(aggregate.clone())));
    layout.accepted_read(
        &guard(aggregate.clone()),
        &[Step::Get(1), Step::Call(read(aggregate))],
        &space,
    );
    assert!(layout.accepted.is_empty());
    layout.accepted_read(&probe, &yes, &space);
    assert_eq!(layout.accepted.get(&id), Some(&1));
}

#[test]
fn bulk_constructors_relocate_internal_calls_and_dynamic_offsets_independently() {
    let mut pool = Pool {
        hosts: vec![
            "vec_new",
            "bytes_new_from_linear_memory",
            "bytes_new",
            "vec_new_from_linear_memory",
            "vec_len",
        ],
        ..Pool::default()
    };
    let mut code = Adapter {
        // Provisional index 0 refers to both a host and an internal call.
        ops: vec![Invoke(0), Invoke(0), Invoke(2), K(37), Invoke(4)],
        checks: vec![(1, 0)],
        dynamic: vec![3],
        ..Adapter::default()
    };
    pool.merge_empty(&Layout::default(), std::slice::from_mut(&mut code));
    assert_eq!(
        pool.hosts,
        [
            "bytes_new_from_linear_memory",
            "vec_new_from_linear_memory",
            "vec_len"
        ]
    );
    assert_eq!(code.checks, [(3, 0)]);
    assert_eq!(code.dynamic, [7]);
    assert!(matches!(
        &code.ops[..],
        [
            K(4),
            K(4),
            Invoke(1),
            Invoke(0),
            K(4),
            K(4),
            Invoke(0),
            K(37),
            Invoke(2)
        ]
    ));
}

#[test]
fn outcome_read_requires_the_exact_edge_carrier_slot_and_projection() {
    let space = linear::Space::default();
    let result = Ty::Result(Box::new(Ty::Val), Box::new(Ty::Error));
    let probe = |ty| Expr::call(Op::IsSome, vec![Expr::one(ty, Step::Get(1))], Ty::Bool);
    let read = |op, ret| Call {
        op,
        ret,
        args: vec![result.clone()],
    };
    let success = read(Op::Unwrap, Ty::Val);
    let failure = read(Op::UnwrapError, Ty::Error);
    let mut layout = Layout::default();
    let ok = layout.intern(Helper::Typed(success.clone())) as usize;
    let err = layout.intern(Helper::Typed(failure.clone())) as usize;
    let guard = probe(result.clone());
    let negative = Expr::call(
        Op::Arithmetic("==".into()),
        vec![guard.clone(), Expr::literal(Ty::Bool, 0)],
        Ty::Bool,
    );
    let yes = [Step::Get(1), Step::Call(success.clone())];
    let no = [Step::Get(1), Step::Call(failure)];
    let present = &guard.code;
    // The scalar used to tag a client success pair is permitted.
    let mut paired = Expr::literal(Ty::Bool, 1).code;
    paired.extend(yes.clone());
    layout.accepted_reads(present, &paired, &no, &space);
    layout.accepted_reads(&negative.code, &no, &yes, &space);
    assert_eq!(layout.accepted.get(&ok), Some(&2));
    assert_eq!(layout.accepted.get(&err), Some(&2));
    layout.accepted.clear();

    layout.accepted_reads(present, &no, &yes, &space);
    layout.accepted_reads(&negative.code, &yes, &no, &space);
    for before in [
        Step::Set(1),
        Step::Invoke("observe".into()),
        Expr::literal(Ty::Bool, 0).code[0].clone(),
        Expr::literal(Ty::U32, 1).code[0].clone(),
    ] {
        layout.accepted_reads(
            present,
            &[before, yes[0].clone(), yes[1].clone()],
            &[],
            &space,
        );
    }
    layout.accepted_reads(present, &[Step::Get(2), yes[1].clone()], &[], &space);
    layout.accepted_reads(
        &probe(Ty::Option(Box::new(Ty::Val))).code,
        &yes,
        &no,
        &space,
    );
    layout.accepted_reads(
        &probe(Ty::LocalOption(Box::new(Ty::Val))).code,
        &yes,
        &no,
        &space,
    );
    layout.accepted_reads(
        &probe(Ty::LocalResult(Box::new(Ty::Val), Box::new(Ty::Error))).code,
        &yes,
        &no,
        &space,
    );
    let wrong = read(Op::Unwrap, Ty::Bool);
    layout.intern(Helper::Typed(wrong.clone()));
    layout.accepted_reads(present, &[Step::Get(1), Step::Call(wrong)], &[], &space);
    let wrong_polarity = Expr::call(
        Op::Arithmetic("==".into()),
        vec![guard.clone(), Expr::literal(Ty::Bool, 1)],
        Ty::Bool,
    );
    layout.accepted_reads(&wrong_polarity.code, &no, &yes, &space);
    assert!(layout.accepted.is_empty());
}

#[test]
fn only_a_mixed_use_requires_a_guarded_replay_site() {
    for ordinary in [false, true] {
        let source = r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract, contractimpl, Error, Val};
        #[contract] pub struct Switch;
        #[contractimpl] impl Switch {
            pub fn selected(x:Result<Val,Error>)->Val reads {} {
                if x.is_ok() { x.unwrap() } else { x.unwrap_err().to_val() }
            }
            OTHER
        }"#;
        let source = source.replace(
            "OTHER",
            if ordinary {
                "pub fn left(x:Result<Val,Error>)->Val { x.unwrap() }
             pub fn right(x:Result<Val,Error>)->Val { x.unwrap_err().to_val() }"
            } else {
                ""
            },
        );
        let mut p = crate::soroban::build(&source).unwrap();
        let methods = p.methods.clone();
        let (wasm, layout) = encode(&p).unwrap();
        for op in [Op::Unwrap, Op::UnwrapError] {
            let id = layout
                .helpers
                .iter()
                .position(|h| matches!(h,Helper::Typed(call) if call.op==op))
                .unwrap();
            assert_eq!(layout.accepted.get(&id), Some(&1));
            assert_eq!(layout.uses[id], 1 + usize::from(ordinary));
            assert_eq!(layout.bindings[id] == Binding::Identity, !ordinary);
            assert_eq!(
                layout
                    .sites
                    .iter()
                    .flatten()
                    .filter(|s| matches!(s.action,Action::Guarded{helper,..} if helper==id))
                    .count(),
                usize::from(ordinary)
            );
        }
        decode(&mut p, &wasm).unwrap();
        for (got, want) in p.methods.iter().zip(methods) {
            assert_eq!(got.code, want.code);
        }
    }
}
