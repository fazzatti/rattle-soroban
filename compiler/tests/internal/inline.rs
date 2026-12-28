//! The inliner must never read the caller's locals or leave a branch
//! whose target changed when the call frame disappeared.
use super::*;
use I::{I64Const as K, LocalGet as G};

fn adapter(ops: Vec<I<'static>>) -> Adapter {
    Adapter {
        ops,
        ..Adapter::default()
    }
}

#[test]
fn stack_order_and_lexical_ownership_are_required() {
    for ops in [
        vec![G(0)],
        vec![G(1), G(0), I::I64Sub],
        vec![G(0), G(1)],
        vec![G(0), G(1), G(0), I::I64Sub, I::I64Add],
        vec![G(0), G(1), I::LocalSet(1)],
        vec![G(0), G(1), I::I64Sub, I::Return],
        vec![G(0), G(1), I::I64Sub, I::Br(0)],
        vec![G(0), G(1), I::If(Block::Empty)],
        vec![G(0), G(1), I::Unreachable],
        vec![G(0), G(1), I::End],
    ] {
        assert!(adapter(ops).template(2, 1).is_none());
    }
    let mut scratch = adapter(vec![K(0)]);
    scratch.dynamic.push(0);
    assert!(scratch.template(0, 1).is_none());
    let mut nested = adapter(vec![G(0), I::Call(1)]);
    nested.checks.push((1, 1));
    assert!(nested.template(1, 1).is_none());
}

#[test]
fn an_extra_test_or_wide_constant_can_outweigh_a_call() {
    let a = adapter(vec![G(0), G(1), I::I64Eq, I::I64ExtendI32U]);
    assert!(a.template(2, 1).is_some());
    assert!(a.template(2, 40).is_none());
    let b = adapter(vec![K(i64::MIN), K(3), I::Call(1)]);
    assert!(b.template(0, 1).is_some());
    assert!(b.template(0, 3).is_none());
    let check = adapter(vec![
        G(0),
        I::I64Eqz,
        I::If(Block::Empty),
        I::Unreachable,
        I::End,
        K(2),
    ]);
    assert!(check.template(1, 2).is_some());
    assert!(check.template(1, 4).is_none());
}

fn compare(op: &str, ty: Ty) -> Call {
    Call {
        op: Op::Arithmetic(op.into()),
        args: vec![ty; 2],
        ret: Ty::Bool,
    }
}

#[test]
fn predicates_require_exact_operands_width_and_no_hidden_effects() {
    let helper = Helper::Typed(compare("<", Ty::U32));
    let exact = || adapter(vec![G(0), G(1), I::I64LtU, I::I64ExtendI32U]);
    let (short, guard) = exact().predicate(&helper).unwrap();
    assert_eq!(guard.bytes, [0x5a, 0x04, 0x40, 0, 0x0b]);
    assert!(matches!(short.ops.as_slice(), [I::I64LtU]));
    assert_eq!(short.bytes, [0x54]);

    let mut unary = compare("<", Ty::U32);
    unary.args.pop();
    let mut word = compare("<", Ty::U32);
    word.ret = Ty::U32;
    for other in [
        Helper::Typed(unary),
        Helper::Typed(word),
        Helper::Buffer(compare("<", Ty::U32)),
    ] {
        assert!(exact().predicate(&other).is_none());
    }
    for ops in [
        vec![G(1), G(0), I::I64LtU, I::I64ExtendI32U],
        vec![G(0), G(1), I::I64LtU, I::I64ExtendI32S],
        vec![G(0), G(1), I::I32Eq, I::I64ExtendI32U],
        vec![G(0), G(1), I::Call(0), I::I64ExtendI32U],
        vec![G(0), G(1), I::I64LtU, I::I64ExtendI32U, I::Nop],
    ] {
        assert!(adapter(ops).predicate(&helper).is_none());
    }
    let mut raw = exact();
    raw.locals = 1;
    assert!(raw.predicate(&helper).is_none());
    let mut scratch = exact();
    scratch.dynamic.push(1);
    assert!(scratch.predicate(&helper).is_none());
    let mut indirect = exact();
    indirect.checks.push((2, 1));
    assert!(indirect.predicate(&helper).is_none());
}

#[test]
fn repeated_predicates_release_the_body_but_preserve_ordinary_users() {
    for ordinary in [0, 1, 24] {
        let mut p = crate::soroban::build(
            "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn score(a:u32,b:u32)->u32{a}",
        )
        .unwrap();
        let test = compare("<", Ty::U32);
        let input = || [Step::Get(0), Step::Get(1), Step::Call(test.clone())];
        let code = &mut p.methods[0].code;
        code.truncate(6);
        for _ in 0..24 {
            code.extend(input());
            code.push(Step::If(vec![Step::Get(0)], vec![Step::Get(1)]));
            code.push(Step::Drop);
        }
        for _ in 0..ordinary {
            code.extend(input());
            code.push(Step::Drop);
        }
        code.push(Step::Get(0));
        let expected = code.clone();
        let (bytes, layout) = encode(&p).unwrap();
        let id = layout
            .helpers
            .iter()
            .position(|h| h == &Helper::Typed(test.clone()))
            .unwrap();
        assert_eq!(layout.uses[id], ordinary);
        assert_eq!(
            layout.sites[0]
                .iter()
                .filter(|site| matches!(site.action, Action::Predicate(h) if h == id))
                .count(),
            24
        );
        assert_eq!(
            layout.sites[0]
                .iter()
                .filter(|site| matches!(site.action, Action::Adapter{helper,..} if helper == id))
                .count(),
            ordinary
        );
        assert_eq!(layout.retained.contains(&id), ordinary == 24);
        assert_eq!(
            matches!(layout.bindings[id], Binding::Inline(_)),
            ordinary != 24
        );
        lift::decode(&mut p, &bytes).unwrap();
        assert_eq!(p.methods[0].code, expected);
    }
}

#[test]
fn an_identical_adapter_needed_by_another_type_is_still_reachable() {
    let mut layout = Layout::default();
    let left = Helper::Typed(compare("==", Ty::U32));
    let right = Helper::Typed(compare("==", Ty::I32));
    for _ in 0..24 {
        layout.intern(left.clone());
        layout.intern(right.clone());
    }
    layout.predicates.entry(0).or_default().uses = 24;
    let equality = || adapter(vec![G(0), G(1), I::I64Eq, I::I64ExtendI32U]);
    let bodies = [equality(), equality()];
    layout.prepare_predicates(&bodies);
    let code = layout.compact(&bodies, 0).unwrap();
    assert_eq!(code.len(), 1);
    assert_eq!(layout.uses, [0, 24]);
    assert!(matches!(layout.predicate(0), Some(Binding::Inline(_))));
    assert_eq!(layout.predicate(1), None);
    assert_eq!(layout.bindings, [Binding::Call(0), Binding::Call(0)]);
}

#[test]
fn only_the_unbounded_loop_needs_a_full_comparison_word() {
    let mut p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn score(a:u32,b:u32)->u32{a}",
    )
    .unwrap();
    let test = compare("<", Ty::U32);
    let guard = || vec![Step::Get(0), Step::Get(1), Step::Call(test.clone())];
    let body = || vec![Step::Get(1), Step::Set(0), Step::Get(0)];
    let code = &mut p.methods[0].code;
    code.truncate(6);
    code.extend(guard());
    code.push(Step::If(vec![Step::Get(0)], vec![Step::Get(1)]));
    code.push(Step::Drop);
    code.push(Step::While(guard(), body()));
    code.push(Step::Drop);
    code.push(Step::Bounded(guard(), body(), 3));
    code.push(Step::Drop);
    code.push(Step::Get(0));
    let expected = code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    let id = layout
        .helpers
        .iter()
        .position(|h| h == &Helper::Typed(test.clone()))
        .unwrap();
    // The direct if and the counted guard both consume an i32.
    // Only the ordinary while still widens to a word before i64.eqz.
    assert_eq!(layout.predicates[&id].uses, 2);
    assert_eq!(layout.uses[id], 1);
    assert_eq!(
        layout.sites[0]
            .iter()
            .filter(|s| matches!(s.action, Action::LoopPredicate(_)))
            .count(),
        1
    );
    assert_eq!(
        layout.sites[0]
            .iter()
            .filter(|s| matches!(s.action, Action::LoopDrop))
            .count(),
        1
    );
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, expected);
}

#[test]
fn only_rejecting_comparisons_with_a_discarded_unit_release_the_assert_adapter() {
    for shared in [false, true] {
        let mut p = crate::soroban::build(
            "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn score(a:u32,b:u32)->u32{a}",
        )
        .unwrap();
        let test = compare("<", Ty::U32);
        let input = || [Step::Get(0), Step::Get(1), Step::Call(test.clone())];
        let body = &mut p.methods[0].code;
        body.truncate(6);
        for _ in 0..8 {
            body.extend(input());
            body.extend([Step::Call(assertion()), Step::Drop]);
        }
        body.extend(input());
        body.extend([Step::If(vec![Step::Get(0)], vec![Step::Get(1)]), Step::Drop]);
        if shared {
            body.extend(input());
            body.extend([Step::Call(assertion()), Step::Set(2)]);
            p.methods[0].locals.push(Ty::Void);
        }
        p.methods[0].code.push(Step::Get(1));
        let before = p.methods[0].code.clone();
        let (wasm, layout) = encode(&p).unwrap();
        let id = |call: &Call| {
            layout
                .helpers
                .iter()
                .position(|h| matches!(h,Helper::Typed(c) if c==call))
                .unwrap()
        };
        let cmp = id(&test);
        let check = id(&assertion());
        assert_eq!(layout.uses[cmp], usize::from(shared));
        assert_eq!(layout.uses[check], usize::from(shared));
        assert_eq!(
            layout.sites[0]
                .iter()
                .filter(|s| matches!(s.action,Action::AssertPredicate(h) if h==cmp))
                .count(),
            8
        );
        assert!(layout.predicate(cmp).is_some() && layout.guard(cmp).is_some());
        assert!(layout.guard(check).is_none());
        lift::decode(&mut p, &wasm).unwrap();
        assert_eq!(p.methods[0].code, before);
    }
    let mut wrong = assertion();
    wrong.ret = Ty::Bool;
    for steps in [
        vec![Step::Call(assertion())],
        vec![Step::Call(wrong), Step::Drop],
    ] {
        assert!(!discarded_assertion(&steps));
    }
}

#[test]
fn discarded_assertions_use_the_exact_complement_without_exchanging_operands() {
    // Check actual comparison opcodes for the normal and trapping paths.
    // In particular, reversing signed >= into unsigned < changes every
    // comparison that straddles zero.
    for (symbol, ty, op, native, inverse) in [
        ("==", Ty::I64, I::I64Eq, 0x51, 0x52),
        ("!=", Ty::I64, I::I64Ne, 0x52, 0x51),
        ("<", Ty::I64, I::I64LtS, 0x53, 0x59),
        ("<", Ty::U64, I::I64LtU, 0x54, 0x5a),
        (">", Ty::I64, I::I64GtS, 0x55, 0x57),
        (">", Ty::U64, I::I64GtU, 0x56, 0x58),
        ("<=", Ty::I64, I::I64LeS, 0x57, 0x55),
        ("<=", Ty::U64, I::I64LeU, 0x58, 0x56),
        (">=", Ty::I64, I::I64GeS, 0x59, 0x53),
        (">=", Ty::U64, I::I64GeU, 0x5a, 0x54),
    ] {
        let helper = Helper::Typed(compare(symbol, ty));
        let code = adapter(vec![G(0), G(1), op, I::I64ExtendI32U]);
        let (test, reject) = code.predicate(&helper).unwrap();
        assert_eq!(test.bytes, [native]);
        assert_eq!(reject.bytes, [inverse, 0x04, 0x40, 0, 0x0b]);
    }
}
