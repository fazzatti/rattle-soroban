//! Exercise matching, relocation and cost gates without frontend aliases.
use super::*;

fn checked(slot: u32, tag: i32) -> Vec<I<'static>> {
    vec![
        Get(slot),
        I::I32WrapI64,
        I::I32Const(tag),
        I::I32Ne,
        I::If(Block::Empty),
        I::Unreachable,
        I::End,
        Get(slot),
    ]
}

fn reader(fixed: bool) -> Adapter {
    let slot = if fixed { 1 } else { 2 };
    let field = if fixed { I64Const(4) } else { Get(1) };
    let mut ops = vec![Get(0), field, I::Call(0), Set(slot)];
    ops.extend(checked(slot, 4));
    Adapter {
        ops,
        locals: 1,
        ..Adapter::default()
    }
}

#[test]
fn guards_require_a_closed_trap_and_the_same_return_word() {
    let expected = guard(&checked(0, 4), 0).unwrap();
    assert_eq!(guard(&checked(3, 4), 3).unwrap(), expected);
    assert_ne!(guard(&checked(0, 5), 0).unwrap(), expected);
    for (at, op) in [(0, Get(1)), (1, I::Drop), (5, I::Return), (7, Get(1))] {
        let mut ops = checked(0, 4);
        ops[at] = op;
        assert!(guard(&ops, 0).is_none());
    }
    for mut test in [
        vec![I64Const(1), I::I64GtU],
        vec![I64Const(2), I::I64Ne],
        vec![I64Const(255), I::I64And, I64Const(3), I::I64Ne],
    ] {
        let bytes = encoded(&test);
        test.insert(0, Get(2));
        test.extend([I::If(Block::Empty), I::Unreachable, I::End, Get(2)]);
        assert_eq!(guard(&test, 2).unwrap(), bytes);
    }
}

#[test]
fn only_adjacent_ordered_host_arguments_and_exact_private_writes_may_split() {
    let checks = BTreeMap::from([(guard(&checked(0, 4), 0).unwrap(), 0)]);
    let accepts = |a: &Adapter, n, uses| a.split_host(n, 1, uses, &checks).is_some();
    assert!(accepts(&reader(false), 2, 2));
    assert!(accepts(&reader(true), 1, 1));
    assert!(!accepts(&reader(true), 1, 40));
    assert!(!accepts(&reader(false), 200, 1));
    assert!(!accepts(&reader(false), 1, 1));
    assert!(reader(false)
        .split_host(2, 1, 1, &BTreeMap::new())
        .is_none());
    for (at, op) in [
        (0, Get(1)),
        (1, Get(0)),
        (2, I::Call(1)),
        (3, Set(1)),
        (4, Get(0)),
    ] {
        let mut a = reader(false);
        a.ops[at] = op;
        assert!(!accepts(&a, 2, 1));
    }
    let mut nested = reader(false);
    nested.checks.push((2, 0));
    assert!(!accepts(&nested, 2, 1));
    let mut dynamic = reader(true);
    dynamic.dynamic.push(1);
    assert!(!accepts(&dynamic, 1, 1));
    let mut large = reader(true);
    large.ops[1] = I64Const(i64::MAX);
    assert!(!accepts(&large, 1, 3));
}

#[test]
fn final_layout_retargets_aliases_and_calls_inside_surviving_adapters() {
    let mut layout = Layout {
        imports: 1,
        ..Layout::default()
    };
    for (id, arity) in [2, 1, 2, 2, 1].into_iter().enumerate() {
        layout.intern(Helper::Typed(Call {
            op: Op::Literal(id.to_string()),
            args: vec![Ty::Val; arity],
            ret: Ty::Val,
        }));
    }
    let check = Adapter {
        ops: checked(0, 4),
        ..Adapter::default()
    };
    let alias = Adapter {
        ops: vec![Get(0), Get(1), I::Call(0)],
        checks: vec![(2, 0)],
        ..Adapter::default()
    };
    let caller = Adapter {
        ops: vec![Get(0), Get(1), I::Call(2), I64Const(1), I::I64Add],
        checks: vec![(2, 2)],
        ..Adapter::default()
    };
    let adapters = [reader(false), check, alias, caller, reader(true)];
    let code = layout.compact(&adapters, 0).unwrap();
    assert_eq!(code.len(), 2);
    assert_eq!(layout.retained, [1, 3]);
    assert_eq!(layout.bindings[0], layout.bindings[2]);
    assert_eq!(layout.bindings[1], Binding::Call(1));
    assert_eq!(layout.bindings[3], Binding::Call(2));
    let expanded = |i: usize| layout.expand(layout.bindings[i]).collect::<Vec<_>>();
    assert!(matches!(expanded(0).as_slice(), [I::Call(0), I::Call(1)]));
    assert!(matches!(
        expanded(4).as_slice(),
        [I64Const(4), I::Call(0), I::Call(1)]
    ));
    let mut expected = w::Function::new([]);
    for op in [
        Get(0),
        Get(1),
        I::Call(0),
        I::Call(1),
        I64Const(1),
        I::I64Add,
        I::End,
    ] {
        expected.instruction(&op);
    }
    assert_eq!(
        adapters[3].finish(&layout, 0).into_raw_body(),
        expected.into_raw_body()
    );
}

#[test]
fn excessive_shared_use_or_a_different_check_keeps_original_calls() {
    for (tag, uses) in [(5, 1), (4, 10)] {
        let mut layout = Layout {
            imports: 1,
            ..Layout::default()
        };
        for n in [2, 2, 1] {
            layout.helpers.push(Helper::Typed(Call {
                op: Op::Check,
                args: vec![Ty::Val; n],
                ret: Ty::Val,
            }));
            layout.uses.push(uses);
        }
        let check = Adapter {
            ops: checked(0, tag),
            ..Adapter::default()
        };
        let code = layout
            .compact(&[reader(false), reader(false), check], 0)
            .unwrap();
        assert_eq!(code.len(), 2);
        assert_eq!(
            layout.bindings,
            [Binding::Call(1), Binding::Call(1), Binding::Call(2)]
        );
    }
}

#[test]
fn sign_splitting_requires_a_retained_word_and_an_exact_short_suffix() {
    let mut layout = Layout {
        imports: 1,
        helpers: vec![Helper::Word(Ty::I128, 1)],
        bindings: vec![Binding::Call(1)],
        retained: vec![0],
        ..Layout::default()
    };
    let mut a = Adapter {
        ops: vec![Get(0), I::Call(0), I64Const(0), I::I64GeS, I::I64ExtendI32U],
        checks: vec![(1, 0)],
        ..Adapter::default()
    };
    let split = layout.split_sign(&a, 4).unwrap();
    assert!(split.prefix.is_empty());
    assert_eq!(split.checker, 0);
    assert!(matches!(
        split.tail,
        [I64Const(0), I::I64GeS, I::I64ExtendI32U]
    ));
    assert!(layout.split_sign(&a, 5).is_none());
    a.ops[3] = I::I64LtS;
    assert!(layout.split_sign(&a, 1).is_some());
    a.locals = 1;
    assert!(layout.split_sign(&a, 1).is_none());
    a.locals = 0;
    a.dynamic.push(1);
    assert!(layout.split_sign(&a, 1).is_none());
    a.dynamic.clear();
    a.checks[0] = (1, 1);
    assert!(layout.split_sign(&a, 1).is_none());
    a.checks[0] = (1, 0);
    for binding in [Binding::Identity, Binding::Call(0)] {
        layout.bindings[0] = binding;
        assert!(layout.split_sign(&a, 1).is_none());
    }
    layout.bindings[0] = Binding::Call(1);
    layout.helpers[0] = Helper::ArrayInput;
    assert!(layout.split_sign(&a, 1).is_none());
}
