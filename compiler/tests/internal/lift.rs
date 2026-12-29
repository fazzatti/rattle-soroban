//! Check the lifter on its own, after the byte-for-byte replay gate.
use super::*;

fn program() -> Program {
    crate::soroban::build("#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn value()->u32{1}")
        .unwrap()
}

#[test]
fn initialization_requires_the_exact_call_and_drop_pair() {
    let p = program();
    let layout = Layout::default();
    for data in [
        [0x10, 1, 0x1a, 0x0b],
        [0x10, 2, 0x1a, 0x0b],
        [0x10, 1, 0x01, 0x0b],
    ] {
        let site = [Site {
            at: 0,
            action: Action::Initialize(1),
        }];
        let input = OperatorsReader::new(wasmparser::BinaryReader::new(&data, 0));
        let result = method(
            input,
            &p,
            &layout,
            Cursor {
                remaining: &site,
                ..Cursor::default()
            },
        );
        if data[1] == 1 && data[2] == 0x1a {
            assert!(result.unwrap().is_empty());
        } else {
            assert!(result.unwrap_err().contains("memory initialization"));
        }
    }
}

#[test]
fn statements_require_an_exact_unit_an_empty_fallback_and_an_immediate_drop() {
    let unit = Expr::void().code;
    let drop = Step::Drop;
    let mut yes = vec![Step::Get(0), Step::Set(1)];
    yes.extend_from_slice(&unit);
    assert_eq!(statement(&yes, &unit, Some(&drop)), Some(&yes[..2]));
    assert_eq!(statement(&unit, &unit, Some(&drop)), Some(&unit[..0]));
    assert!(statement(&yes, &unit, None).is_none());
    assert!(statement(&yes, &unit, Some(&Step::Return)).is_none());
    assert!(statement(&yes, &yes, Some(&drop)).is_none());
    assert!(statement(&yes[..2], &unit, Some(&drop)).is_none());
    for not_unit in [
        Expr::literal(Ty::Void, "00").code,
        Expr::literal(Ty::U32, 0).code,
        Expr::call(Op::Assert, vec![Expr::literal(Ty::Bool, 0)], Ty::Void).code,
        vec![Step::Call(Call {
            op: Op::Literal("0".into()),
            args: vec![Ty::U32],
            ret: Ty::Void,
        })],
    ] {
        assert!(statement(&not_unit, &not_unit, Some(&drop)).is_none());
    }
}

#[test]
fn statement_predicates_accept_only_empty_blocks_and_recover_typed_arms() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn maximum(a:i32,b:i32)->i32
ensures { result >= a && result >= b } {
    let mut answer=a;
    if a < b { answer=b; }
    answer
}"#;
    let mut p = crate::soroban::build(source).unwrap();
    let (bytes, layout) = encode(&p).unwrap();
    let helper = layout.sites[0]
        .iter()
        .find_map(|s| match s.action {
            Action::StatementPredicate(id) => Some(id),
            _ => None,
        })
        .unwrap();
    let original = p.methods[0].code.clone();
    decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original);
    let site = [Site {
        at: 0,
        action: Action::StatementPredicate(helper),
    }];
    let check = |data: &[u8]| {
        let cursor = Cursor {
            remaining: &site,
            ..Cursor::default()
        };
        let mut input = OperatorsReader::new(wasmparser::BinaryReader::new(data, 0));
        read(&mut input, &p, &layout, W::End, cursor)
    };
    let arm = check(&[0x53, 0x04, 0x40, 0x20, 0, 0x21, 1, 0x0b, 0x0b]).unwrap();
    let unit = Expr::void().code;
    let mut yes = vec![Step::Get(0), Step::Set(1)];
    yes.extend_from_slice(&unit);
    assert_eq!(&arm[1..], &[Step::If(yes, unit), Step::Drop]);
    assert!(check(&[0x53, 0x04, 0x7e])
        .unwrap_err()
        .contains("consuming if"));
    assert!(check(&[0x53, 0x04, 0x40, 0x05, 0x0b, 0x0b])
        .unwrap_err()
        .contains("block boundary"));
    crate::compile(source, true)
        .unwrap()
        .checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap();
    let wrong = crate::compile(&source.replace("result >= a", "result <= a"), true).unwrap();
    assert_eq!(wrong.wasm, bytes);
    let error = wrong
        .checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap_err();
    assert!(error.to_string().contains("ensures"), "{error}");
}

#[test]
fn the_end_of_a_branch_cannot_terminate_a_loop_condition() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    let mut ops = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x0b], 0));
    let error = read(&mut ops, &p, &layout, W::I64Eqz, Cursor::default()).unwrap_err();
    assert!(error.contains("method instruction"), "{error}");
}

#[test]
fn unexpected_method_instructions_are_errors_instead_of_truncating_the_lift() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    // An aligned immediate can only introduce a buffer allocation call.
    for data in [&[0x42, 0, 0x0b][..], &[0x42, 0, 0x10, 0, 0x0b]] {
        let mut input = OperatorsReader::new(wasmparser::BinaryReader::new(data, 0));
        let err = read(&mut input, &p, &layout, W::End, Cursor::default()).unwrap_err();
        assert!(err.contains("buffer address"), "{err}");
    }
    // An unexpected i64.const 1 immediately before the correct end.
    let mut ops = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x42, 1, 0x0b], 0));
    let error = read(&mut ops, &p, &layout, W::End, Cursor::default()).unwrap_err();
    assert!(error.contains("method instruction"), "{error}");
}

#[test]
fn canonical_nested_control_flow_lifts_back_to_the_original_methods() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
fn select(n: u32) -> u32 {
    if n == 0 { return 1; }
    n
}
#[contract]
pub fn visit(xs: Vec<u32>) {
    for i in 0..xs.len() {
        let x = xs.get_unchecked(i);
        let chosen = select(x);
        ensure!(chosen > 0);
    }
}
"#,
    )
    .unwrap();
    let (bytes, _) = encode(&p).unwrap();
    let original = p.methods.clone();
    // The public replay entry point checks the entire module before lifting.
    let mut changed = bytes.clone();
    changed.push(0);
    assert!(decode(&mut p, &changed)
        .unwrap_err()
        .contains("canonical module"));
    decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original[0].code);
    assert_eq!(p.methods[1].code, original[1].code);
}

#[test]
fn an_instruction_after_the_method_end_is_rejected() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    let ops = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x0b, 0x01], 0));
    let err = method(ops, &p, &layout, Cursor::default()).unwrap_err();
    assert!(err.contains("trailing method instructions"), "{err}");
    let ops = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x41, 1, 0x0b], 0));
    assert!(method(ops, &p, &layout, Cursor::default())
        .unwrap_err()
        .contains("block boundary"));
}

#[test]
fn a_branch_inside_a_loop_must_target_a_known_label() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    // Empty block, loop, condition delimiter, br_if 1, invalid br 2.
    let bytes = [0x02, 0x40, 0x03, 0x40, 0x50, 0x0d, 1, 0x0c, 2, 0x0b, 0x0b];
    let mut ops = OperatorsReader::new(wasmparser::BinaryReader::new(&bytes, 0));
    let error = read(&mut ops, &p, &layout, W::End, Cursor::default()).unwrap_err();
    assert!(error.contains("result block"), "{error}");
}

#[test]
fn malformed_nested_bodies_propagate_the_delimiter_error() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    for bytes in [
        &[0x04, 0x7e, 0x0b][..],
        &[0x04, 0x7e, 0x05, 0x42, 1, 0x0b],
        &[0x02, 0x7e, 0x42, 1, 0x0b],
        &[0x02, 0x40, 0x03, 0x40, 0x0b],
    ] {
        let mut ops = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
        let err = read(&mut ops, &p, &layout, W::End, Cursor::default()).unwrap_err();
        assert!(err.contains("block boundary"), "{err}");
    }
}

#[test]
fn local_result_labels_survive_an_intervening_if() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]pub fn run(v:Option<u32>)->u32 {
 v.map(|n| {if n==0 {return 1u32;} n}).unwrap_or(0)
}"#,
    )
    .unwrap();
    let (module, _) = encode(&p).unwrap();
    let code = p.methods[0].code.clone();
    decode(&mut p, &module).unwrap();
    assert_eq!(p.methods[0].code, code);
}

#[test]
fn compact_loops_recover_both_regions_and_all_active_labels() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]pub fn run(n:u32)->u32 {
    let mut total=0u32;
    #[bounded(3)] 'outer: for i in 0..n {
        let mut j=0u32;
        #[bounded(19)] while j<i {
            if j==n {break 'outer;}
            total=total.wrapping_add(3);
            total=total.wrapping_sub(1);
            j+=1;
        }
    }
    total
}"#,
    )
    .unwrap();
    let original = p.methods.clone();
    assert_eq!(counters(&p.methods[0].code), 2);
    let (bytes, _) = encode(&p).unwrap();
    decode(&mut p, &bytes).unwrap();
    for (method, expected) in p.methods.iter().zip(original) {
        assert_eq!(method.code, expected.code);
    }
}

#[test]
fn the_loop_prefix_and_both_body_delimiters_are_checked() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    let fail = |bytes: &[u8]| {
        let mut r = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
        read(&mut r, &p, &layout, W::End, Cursor::default()).unwrap_err()
    };
    assert!(fail(&[0x42, 0x7c, 0x0b]).contains("counter"));
    // -4, local.set 0, loop, invalid test boundary.
    let mut bytes = vec![0x42, 0x7c, 0x21, 0, 0x03, 0x40, 0x0b];
    assert!(fail(&bytes).contains("boundary"));
    bytes.pop();
    bytes.extend([
        0x50, 0x45, 0x04, 0x40, 0x20, 0, 0x50, 0x04, 0x40, 0, 0x0b, 0x01,
    ]);
    assert!(fail(&bytes).contains("boundary"));
    bytes.pop();
    // End the body with a drop and a read of the private counter.
    bytes.extend([0x1a, 0x20, 0]);
    for step in [0, 3, 5, 0x7f] {
        let mut wrong = bytes.clone();
        wrong.extend([0x42, step]);
        assert!(fail(&wrong).contains("stride"));
    }
    let mut layout = layout;
    let id = layout.intern(Helper::ArrayInput);
    let function = layout.method(0);
    layout.retained.push(id as usize);
    assert!(fail_without_argument(&p, &layout, function as u8).contains("source argument"));
}

fn fail_without_argument(p: &Program, layout: &Layout, id: u8) -> String {
    let bytes = [0x42, 0, 0x10, id, 0x0b];
    let mut r = OperatorsReader::new(wasmparser::BinaryReader::new(&bytes, 0));
    read(&mut r, p, layout, W::End, Cursor::default()).unwrap_err()
}

#[test]
fn sites_consume_exact_operands_and_no_unscheduled_calls() {
    let p = program();
    let mut layout = Layout {
        imports: 2,
        ..Layout::default()
    };
    let call = Call {
        op: Op::Check,
        args: vec![Ty::Val],
        ret: Ty::Val,
    };
    layout.helpers = vec![Helper::Typed(call.clone()), Helper::ArrayInput];
    layout.bindings = vec![Binding::Call(1), Binding::Call(2)];
    layout.retained = vec![1];
    let site = Site {
        at: 0,
        action: Action::Adapter {
            helper: 0,
            address: None,
        },
    };
    let check = |bytes: &[u8], remaining: &[Site]| {
        let ops = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 12));
        method(
            ops,
            &p,
            &layout,
            Cursor {
                base: 12,
                remaining,
                blocks: vec![],
            },
        )
    };
    assert_eq!(
        check(&[0x10, 1, 0x0b], &[site]).unwrap(),
        [Step::Call(call)]
    );
    for target in [0, 2, 3, 4] {
        let msg = check(&[0x10, target, 0x0b], &[site]).unwrap_err();
        assert!(msg.contains("adapter instruction"), "{msg}");
    }
    for target in [0, 1, 2, 4] {
        assert!(check(&[0x10, target, 0x0b], &[])
            .unwrap_err()
            .contains("unexpected call"));
    }
    let address = Site {
        action: Action::Adapter {
            helper: 0,
            address: Some(Address {
                packed: 24,
                counter: None,
            }),
        },
        ..site
    };
    assert!(check(&[0x42, 16, 0x10, 1, 0x0b], &[address])
        .unwrap_err()
        .contains("buffer address"));
    assert!(check(&[0x42, 24, 0x10, 1, 0x0b], &[address]).is_ok());
    let shifted = Site {
        action: Action::Adapter {
            helper: 0,
            address: Some(Address {
                packed: 24,
                counter: Some(2),
            }),
        },
        ..site
    };
    for (index, op) in [(1, 0x7c), (2, 0x7d), (2, 0x7c)] {
        let checked = check(&[0x42, 24, 0x20, index, op, 0x10, 1, 0x0b], &[shifted]);
        if index == 2 && op == 0x7c {
            assert!(checked.is_ok());
        } else {
            assert!(checked.unwrap_err().contains("displacement"));
        }
    }
    let late = Site { at: 1, ..site };
    assert!(check(&[0x0b], &[late]).unwrap_err().contains("unconsumed"));
    let bad = Site {
        action: Action::Adapter {
            helper: 1,
            address: None,
        },
        ..site
    };
    assert!(check(&[0x10, 2, 0x0b], &[bad])
        .unwrap_err()
        .contains("internal helper"));
}

#[test]
fn repeated_zero_width_sites_precede_the_next_real_operator() {
    let p = program();
    let mut layout = Layout::default();
    let call = Call {
        op: Op::Check,
        args: vec![Ty::Val],
        ret: Ty::Val,
    };
    let literal = Call {
        op: Op::Literal("0".into()),
        args: Vec::new(),
        ret: Ty::Bool,
    };
    layout.helpers = vec![Helper::Typed(call.clone()), Helper::Typed(literal.clone())];
    layout.bindings = vec![Binding::Identity, Binding::Constant(0)];
    let sites = [0, 0, 1].map(|helper| Site {
        at: 0,
        action: Action::Adapter {
            helper,
            address: None,
        },
    });
    let check = |bytes: &[u8]| {
        let ops = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
        method(
            ops,
            &p,
            &layout,
            Cursor {
                remaining: &sites,
                ..Cursor::default()
            },
        )
    };
    let code = check(&[0x42, 0, 0x0b]).unwrap();
    assert_eq!(
        code,
        [
            Step::Call(call.clone()),
            Step::Call(call),
            Step::Call(literal)
        ]
    );
    for bytes in [
        &[0x42, 8, 0x0b][..],
        &[0x42, 0x7f, 0x0b],
        &[0x10, 0, 0x0b],
        &[0x42],
    ] {
        assert!(check(bytes).unwrap_err().contains("adapter instruction"));
    }
}

#[test]
fn each_inlined_operand_is_checked_on_its_own() {
    let p = program();
    let mut layout = Layout::default();
    let call = Call {
        op: Op::Arithmetic("==".into()),
        args: vec![Ty::U32, Ty::U32],
        ret: Ty::Bool,
    };
    layout.intern(Helper::Typed(call.clone()));
    let eq = Adapter {
        ops: vec![I::LocalGet(0), I::LocalGet(1), I::I64Eq, I::I64ExtendI32U],
        ..Adapter::default()
    };
    let bodies = layout.compact(&[eq], 0).unwrap();
    assert!(bodies.is_empty());
    let remaining = [Site {
        at: 0,
        action: Action::Adapter {
            helper: 0,
            address: None,
        },
    }];
    let read = |bytes: &[u8]| {
        let ops = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
        method(
            ops,
            &p,
            &layout,
            Cursor {
                remaining: &remaining,
                ..Cursor::default()
            },
        )
    };
    assert_eq!(read(&[0x51, 0xad, 0x0b]).unwrap(), [Step::Call(call)]);
    for bad in [&[0x52, 0xad, 0x0b][..], &[0x51, 0xac, 0x0b], &[0x51]] {
        assert!(read(bad)
            .unwrap_err()
            .contains("inline adapter instruction"));
    }
}

#[test]
fn restoring_dead_assignments_keeps_the_complete_proof_stream() {
    let mut p = program();
    let word = Call {
        op: Op::Literal("1".into()),
        args: vec![],
        ret: Ty::U32,
    };
    let literal = || Step::Call(word.clone());
    let method = &mut p.methods[0];
    method.locals.extend([Ty::U32; 1]);
    method.code = vec![
        literal(),
        Step::Drop,
        Step::Get(0),
        Step::Set(0),
        Step::Get(0),
        Step::Drop,
        literal(),
        Step::Set(0),
        literal(),
        Step::Set(0),
        Step::Get(0),
    ];
    let expected = method.code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    let folds: Vec<_> = layout.sites[0]
        .iter()
        .filter_map(|s| {
            if let Action::Fold(f) = s.action {
                Some(f)
            } else {
                None
            }
        })
        .collect();
    assert!(matches!(
        folds.as_slice(),
        [
            Fold::Constant(_),
            Fold::Transfer {
                from: 0,
                helper: None,
                to: Some(0)
            },
            Fold::Transfer {
                from: 0,
                helper: None,
                to: None
            },
            Fold::Pass(0)
        ]
    ));
    decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, expected);
}

#[test]
fn replay_rejects_a_different_stack_effect_at_a_discarded_store() {
    let p = program();
    let mut layout = Layout::default();
    let call = Call {
        op: Op::Literal("0".into()),
        args: vec![],
        ret: Ty::U32,
    };
    layout.helpers = vec![Helper::ArrayInput, Helper::Typed(call)];
    layout.bindings = vec![Binding::Call(0), Binding::Call(1)];
    let read = |bytes: &[u8], fold| {
        let ops = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
        method(
            ops,
            &p,
            &layout,
            Cursor {
                remaining: &[Site {
                    at: 0,
                    action: Action::Fold(fold),
                }],
                ..Cursor::default()
            },
        )
    };
    assert_eq!(read(&[0x1a, 0x0b], Fold::Pop(3)).unwrap(), [Step::Set(3)]);
    let redirect = Fold::Read { slot: 5, source: 2 };
    assert_eq!(read(&[0x20, 2, 0x0b], redirect).unwrap(), [Step::Get(5)]);
    for bytes in [[0x20, 5, 0x0b], [0x21, 2, 0x0b]] {
        assert!(read(&bytes, redirect)
            .unwrap_err()
            .contains("shared local read"));
    }
    assert!(read(&[0x0b], Fold::Pop(0))
        .unwrap_err()
        .contains("dead-store"));
    assert!(read(&[0x0b], Fold::Constant(0))
        .unwrap_err()
        .contains("typed constant"));
    assert!(read(&[0x0b], Fold::Constant(1))
        .unwrap_err()
        .contains("not constant"));
}

#[test]
fn only_physical_unary_identities_can_appear_in_an_erased_transfer() {
    let p = program();
    let layout = Layout {
        helpers: vec![
            Helper::Typed(Call {
                op: Op::Check,
                args: vec![Ty::U32],
                ret: Ty::U32,
            }),
            Helper::Typed(Call {
                op: Op::Literal("1".into()),
                args: vec![],
                ret: Ty::U32,
            }),
            Helper::ArrayInput,
            Helper::Buffer(Call {
                op: Op::Data(vec![0]),
                args: vec![Ty::U32],
                ret: Ty::Bytes,
            }),
        ],
        bindings: vec![
            Binding::Call(0),
            Binding::Identity,
            Binding::Identity,
            Binding::Identity,
        ],
        ..Layout::default()
    };
    for id in 0..=layout.helpers.len() {
        let input = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x0b], 0));
        let erased = Fold::Transfer {
            from: 0,
            helper: Some(id),
            to: None,
        };
        let error = method(
            input,
            &p,
            &layout,
            Cursor {
                remaining: &[Site {
                    at: 0,
                    action: Action::Fold(erased),
                }],
                ..Cursor::default()
            },
        )
        .unwrap_err();
        assert!(error.contains("unary identity"), "{error}");
    }
}

#[test]
fn native_comparison_replay_checks_the_signed_opcode_and_its_immediate_consumer() {
    let text = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn minimum(a:i32,b:i32)->i32
ensures { result <= a && result <= b } {
    if a < b { a } else { b }
}"#;
    let p = crate::soroban::build(text).unwrap();
    let (bytes, mut layout) = encode(&p).unwrap();
    let helper = layout.sites[0]
        .iter()
        .find_map(|s| match s.action {
            Action::Predicate(id) => Some(id),
            _ => None,
        })
        .unwrap();
    let site = [Site {
        at: 0,
        action: Action::Predicate(helper),
    }];
    let check = |layout: &Layout, data: &[u8]| -> Res<Code> {
        let mut cursor = Cursor {
            remaining: &site,
            ..Cursor::default()
        };
        let mut reader = OperatorsReader::new(wasmparser::BinaryReader::new(data, 0));
        let mut code = vec![];
        assert!(cursor.visit(&mut reader, layout, &[], &mut code)?);
        assert_eq!(reader.original_position(), 1);
        Ok(code)
    };
    let original = [0x53, 0x04, 0x7e];
    let code = check(&layout, &original).unwrap();
    assert!(
        matches!(code.as_slice(), [Step::Call(Call { op:Op::Arithmetic(name), args, ret:Ty::Bool })]
        if name == "<" && args == &[Ty::I32, Ty::I32])
    );
    assert!(check(&layout, &[0x54, 0x04, 0x7e])
        .unwrap_err()
        .contains("inline adapter"));
    for wrong in [&[0x53][..], &[0x53, 0xa7, 0x04, 0x7e], &[0x53, 0x04, 0x40]] {
        assert!(check(&layout, wrong).unwrap_err().contains("consuming if"));
    }
    layout.predicates.clear();
    assert!(check(&layout, &original)
        .unwrap_err()
        .contains("missing native predicate"));

    let good = crate::compile(text, true).unwrap();
    good.checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap();
    let bad = crate::compile(&text.replace("result <= a", "result >= a"), true).unwrap();
    assert_eq!(bad.wasm, bytes);
    let error = bad
        .checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap_err();
    assert!(error.to_string().contains("ensures"), "{error}");
}

#[test]
fn fixed_array_literal_load_replays_the_checked_typed_index_and_address() {
    let text = r#"#![dialect(Rust)]
#![soroban]
fn pick<T:Copy>(pair:[T;2],right:bool)->T {
    let [x,y]=pair.each_ref();
    if right {*y} else {*x}
}
#[contract] pub fn run(a:u32,b:u32,n:u32)->u32
reads {}
ensures { result == if n==0 {a} else {b} }
{ pick([a,b],n!=0) }
#[contract] pub fn other(a:u32,b:u32)->u32
reads {}
ensures { result == if a>b {a} else {b} }
{
    let pair=[a,b];
    let [x,y]=pair.each_ref();
    if *x>*y {*x} else {*y}
}
"#;
    let mut p = crate::soroban::build(text).unwrap();
    let (bytes, layout) = encode(&p).unwrap();
    assert_eq!(layout.fixed_reads.len(), 4);
    assert!(!layout.helpers.iter().any(
        |h| matches!(h,Helper::Buffer(c) if matches!(&c.op,Op::Host(name) if name=="vec_get"))
    ));
    let before = p.methods.clone();
    decode(&mut p, &bytes).unwrap();
    for (a, b) in before.iter().zip(&p.methods) {
        assert_eq!(a.code, b.code, "{}", a.name);
    }
    let id = layout
        .fixed_reads
        .iter()
        .position(|r| r.offset == 8)
        .unwrap();
    let sites = [Site {
        at: 0,
        action: Action::FixedRead(id),
    }];
    let check = |data: &[u8]| -> Res<Code> {
        let mut cursor = Cursor {
            remaining: &sites,
            ..Cursor::default()
        };
        let mut reader = OperatorsReader::new(wasmparser::BinaryReader::new(data, 0));
        let mut code = vec![];
        assert!(cursor.visit(&mut reader, &layout, &[], &mut code)?);
        assert_eq!(reader.original_position(), 4);
        Ok(code)
    };
    let original = check(&[0xa7, 0x29, 3, 8]).unwrap();
    assert!(matches!(original.as_slice(),
        [Step::Call(Call{op:Op::Literal(k),args:empty,ret:Ty::U32}),
         Step::Call(Call{op:Op::Host(name),args,ret:Ty::U32})]
         if k=="1"&& empty.is_empty() && name=="vec_get" && args==&[Ty::Array(Box::new(Ty::U32),2),Ty::U32]));
    for wrong in [
        &[0x29, 3, 8][..],
        &[0xa7, 0x28, 3, 8],
        &[0xa7, 0x29, 2, 8],
        &[0xa7, 0x29, 3, 0],
        &[0xa7, 0x29, 3],
    ] {
        assert!(check(wrong)
            .unwrap_err()
            .contains("literal fixed-array load"));
    }
    let good = crate::compile(text, true).unwrap();
    good.checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap();
    let bad = crate::compile(&text.replace("if n==0 {a} else {b}", "a"), true).unwrap();
    assert_eq!(bad.wasm, bytes);
    let error = bad
        .checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap_err();
    assert!(error.to_string().contains("ensures"), "{error}");
}

#[test]
fn counted_guards_consume_native_comparisons_and_drop_only_unused_units() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn sum(n:u32)->u32 {
    let mut i=0u32;
    let mut t=1u32;
    #[bounded(19)] while i < n {
        i += 1;
        t = t.wrapping_add(i);
    }
    t
}"#;
    let mut p = crate::soroban::build(source).unwrap();
    let original = p.methods[0].code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    let helper = layout.sites[0]
        .iter()
        .find_map(|s| match s.action {
            Action::LoopPredicate(id) => Some(id),
            _ => None,
        })
        .expect("the final guard uses an unsigned native comparison");
    assert!(layout.sites[0]
        .iter()
        .any(|s| matches!(s.action, Action::LoopDrop)));
    decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original);
    let check = |action, data: &[u8], stop| {
        let site = [Site { at: 0, action }];
        let cursor = Cursor {
            remaining: &site,
            ..Cursor::default()
        };
        let mut reader = OperatorsReader::new(wasmparser::BinaryReader::new(data, 0));
        read(&mut reader, &p, &layout, stop, cursor)
    };
    let guard = Action::LoopPredicate(helper);
    let native = [0x54, 0x04, 0x40]; // i64.lt_u, if void
    assert_eq!(check(guard, &native, W::I32Eqz).unwrap().len(), 1);
    for (bytes, reason) in [
        ([0x53, 0x04, 0x40], "inline adapter"), // signed
        ([0x54, 0x04, 0x7e], "consuming if"),   // i64
        ([0x54, 0x45, 0x04], "consuming if"),   // inverted
    ] {
        assert!(check(guard, &bytes, W::I32Eqz)
            .unwrap_err()
            .contains(reason));
    }
    assert!(check(guard, &native, W::End)
        .unwrap_err()
        .contains("outside"));
    assert!(check(Action::LoopDrop, &[0x0b], W::End)
        .unwrap_err()
        .contains("lacks a bounded loop"));
    let mut reader = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x45, 0x0b], 0));
    assert!(read(&mut reader, &p, &layout, W::I32Eqz, Cursor::default())
        .unwrap_err()
        .contains("word test"));
}

#[test]
fn inline_arithmetic_checks_the_slot_number_and_preserves_the_caller() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn total(a:u32,b:u32)->u32 {a+b}"#;
    let mut program = crate::soroban::build(source).unwrap();
    let code = program.methods[0].code.clone();
    let (bytes, layout) = encode(&program).unwrap();
    let (helper,first)=layout.sites[0].iter().find_map(|s|match s.action {
        Action::Frame{helper,first} if matches!(&layout.helpers[helper],Helper::Typed(c) if matches!(&c.op,Op::Arithmetic(k) if k=="+"))=>Some((helper,first)),
        _=>None
    }).expect("the checked sum has one direct user");
    assert!(first >= 2);
    decode(&mut program, &bytes).unwrap();
    assert_eq!(program.methods[0].code, code);
    let Binding::Inline(template) = layout.bindings[helper] else {
        panic!()
    };
    let raw = &layout.templates[template].bytes;
    let check = |action| -> Res<Code> {
        let site = [Site { at: 0, action }];
        let mut cursor = Cursor {
            remaining: &site,
            ..Cursor::default()
        };
        let mut input = OperatorsReader::new(wasmparser::BinaryReader::new(raw, 0));
        let mut code = vec![];
        assert!(cursor.visit(&mut input, &layout, &[], &mut code)?);
        assert!(input.eof());
        Ok(code)
    };
    let expected = check(Action::Frame { helper, first: 0 }).unwrap();
    assert!(matches!(&expected[..],[Step::Call(Call{op:Op::Arithmetic(k),..})] if k=="+"));
    assert!(check(Action::Frame { helper, first: 1 })
        .unwrap_err()
        .contains("inline adapter instruction"));
    assert!(check(Action::Adapter {
        helper,
        address: None
    })
    .unwrap_err()
    .contains("inline adapter frame"));
}

#[test]
fn direct_calls_require_a_valid_logical_site_and_its_actual_physical_callee() {
    let p = program();
    let layout = Layout {
        imports: 5,
        body_for_method: vec![0],
        ..Layout::default()
    };
    let check = |id, index| {
        let bytes = [0x10, index, 0x0b];
        let mut input = OperatorsReader::new(wasmparser::BinaryReader::new(&bytes, 0));
        let sites = [Site {
            at: 0,
            action: Action::Invoke(id),
        }];
        read(
            &mut input,
            &p,
            &layout,
            W::End,
            Cursor {
                remaining: &sites,
                ..Cursor::default()
            },
        )
    };
    assert_eq!(check(0, 5).unwrap(), [Step::Invoke("value".into())]);
    assert!(check(0, 4).unwrap_err().contains("relocated"));
    assert!(check(0, 6).unwrap_err().contains("relocated"));
    assert!(check(1, 5).unwrap_err().contains("missing direct"));
}

#[test]
fn a_writeback_must_use_its_canonical_buffer_and_call() {
    let mut p =
        crate::soroban::build(include_str!("../compiler_proofs/linear/writebacks.rt")).unwrap();
    crate::soroban::frontend::constants::simplify(&mut p);
    let (_, layout) = encode(&p).unwrap();
    let helper = layout
        .helpers
        .iter()
        .position(|h| matches!(h, Helper::Window(_)))
        .unwrap();
    let site = [Site {
        at: 0,
        action: Action::Adapter {
            helper,
            address: Some(Address {
                packed: 0,
                counter: None,
            }),
        },
    }];
    let bytes = [0x42, 0, 0x1a, 0x0b];
    let mut input = OperatorsReader::new(wasmparser::BinaryReader::new(&bytes, 0));
    let cursor = Cursor {
        remaining: &site,
        ..Cursor::default()
    };
    assert!(read(&mut input, &p, &layout, W::End, cursor)
        .unwrap_err()
        .contains("writeback call"));
}

#[test]
fn a_guarded_outcome_site_requires_its_saved_slot_and_typed_projection() {
    let p = program();
    let mut layout = Layout::default();
    let load = Call {
        op: Op::Unwrap,
        args: vec![Ty::Option(Box::new(Ty::Val))],
        ret: Ty::Val,
    };
    let helper = layout.intern(Helper::Typed(load.clone())) as usize;
    let probe = |layout: &Layout, slot, helper| {
        let site = [Site {
            at: 2,
            action: Action::Guarded { slot, helper },
        }];
        let cursor = Cursor {
            remaining: &site,
            ..Cursor::default()
        };
        let mut input = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x20, 1, 0x0b], 0));
        read(&mut input, &p, layout, W::End, cursor)
    };
    assert!(probe(&layout, 1, helper)
        .unwrap_err()
        .contains("guarded outcome"));
    layout.accepted.insert(helper, 1);
    assert_eq!(
        probe(&layout, 1, helper).unwrap(),
        [Step::Get(1), Step::Call(load)]
    );
    assert!(probe(&layout, 2, helper)
        .unwrap_err()
        .contains("guarded outcome"));
    assert!(probe(&layout, 1, helper + 1)
        .unwrap_err()
        .contains("guarded outcome"));
}

#[test]
fn discarded_block_delimiters_are_required_on_every_path() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    for (bytes, msg) in [
        (&[0x02, 0x40, 0x0b, 0x0b][..], "final drop"),
        (&[0x02, 0x40, 0x0c, 0, 0x0b, 0x0b], "exit lacks a drop"),
        (&[0x02, 0x7e, 0x0d, 0, 0x0b, 0x0b], "conditional exit"),
        (&[0x02, 0x40, 0x45, 0x0d, 1, 0x0b, 0x0b], "conditional exit"),
        (&[0x02, 0x40, 0x41, 0, 0x0b, 0x0b], "block boundary"),
    ] {
        let input = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
        let err = method(input, &p, &layout, Cursor::default()).unwrap_err();
        assert!(err.contains(msg), "{err}");
    }
    let mut source = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(a:i32,b:i32)->i32{if a<b{a}else{b}}",
    )
    .unwrap();
    let (bytes, layout) = encode(&source).unwrap();
    let helper = layout.sites[0]
        .iter()
        .find_map(|s| match s.action {
            Action::Predicate(i) => Some(i),
            _ => None,
        })
        .unwrap();
    decode(&mut source, &bytes).unwrap();
    for data in [&[0x53, 0x04, 0x40][..], &[0x53, 0x45, 0x0c, 0]] {
        let site = [Site {
            at: 0,
            action: Action::ExitPredicate(helper),
        }];
        let input = OperatorsReader::new(wasmparser::BinaryReader::new(data, 0));
        let err = method(
            input,
            &source,
            &layout,
            Cursor {
                remaining: &site,
                ..Cursor::default()
            },
        )
        .unwrap_err();
        assert!(err.contains("lacks its conditional exit"), "{err}");
    }
}
