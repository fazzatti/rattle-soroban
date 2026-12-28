use super::*;

fn view() -> Ty {
    Ty::Slice(Box::new(Ty::U32), 4)
}
fn pair() -> Ty {
    Ty::Tuple(vec![Ty::U32, view()])
}
fn option() -> Ty {
    Ty::Option(Box::new(pair()))
}
fn call(op: Op, args: Vec<Ty>, ret: Ty) -> Step {
    Step::Call(Call { op, args, ret })
}
fn original(kind: u32) -> Code {
    let mut out = vec![call(Op::Pack(vec![]), vec![Ty::U32, view()], pair())];
    let from = || call(Op::Unwrap, vec![option()], pair());
    if kind != 0 {
        out.push(call(Op::Wrap, vec![pair()], option()));
        if kind != 1 {
            out.push(Set(2));
        }
        if kind == 2 {
            out.push(Get(2));
        }
        if kind != 3 {
            out.push(from());
        }
    }
    if kind != 3 {
        out.push(Set(3));
    }
    for (index, t) in [Ty::U32, view()].into_iter().enumerate() {
        if kind == 3 {
            out.extend([Get(2), from()]);
        } else {
            out.push(Get(3));
        }
        out.extend([
            call(Op::Field(index.to_string()), vec![pair()], t),
            Set(4 + index as u32),
        ]);
    }
    out
}

fn rewrite(mut code: Code, enabled: bool) -> Code {
    let types = [Ty::U32, view(), option(), pair(), Ty::U32, view()];
    let mut uses = vec![0; types.len()];
    reads(&code, &mut uses);
    Local {
        types: &types,
        uses,
        argc: 2,
        space: &Space {
            enabled,
            ..Space::default()
        },
    }
    .walk(&mut code);
    code
}
#[test]
fn exact_checked_and_plain_pairs_are_consumed_from_the_stack() {
    for kind in 0..4 {
        let mut code = original(kind);
        assert_eq!(rewrite(code.clone(), true), [Set(5), Set(4)]);
        assert_eq!(rewrite(code.clone(), false), code);
        *code.last_mut().unwrap() = Step::Drop;
        assert_eq!(rewrite(code.clone(), true), [Step::Drop, Set(4)]);
        assert_eq!(
            rewrite(vec![Step::Block(code)], true),
            [Step::Block(vec![Step::Drop, Set(4)])]
        );
    }
}
#[test]
fn reject_changed_consumers_aliases_and_hidden_reads() {
    for kind in 0..4 {
        let alternate = if kind == 3 { 2 } else { 3 };
        for extra in [
            Step::Block(vec![Get(alternate)]),
            Step::If(vec![], vec![Get(alternate)]),
            Step::Bounded(vec![], vec![Get(alternate)], 2),
            Step::While(vec![Get(alternate)], vec![]),
        ] {
            let mut code = original(kind);
            code.push(extra);
            assert_eq!(rewrite(code.clone(), true), code);
        }
        for i in 0..original(kind).len() {
            let mut code = original(kind);
            code[i] = Step::Return;
            assert_eq!(rewrite(code.clone(), true), code, "{kind} step {i}");
        }
    }
    for i in 0..10 {
        let mut code = original(2);
        let n = code.len();
        match i {
            0 => code[1] = call(Op::Convert, vec![pair()], option()),
            1 => code[1] = call(Op::Wrap, vec![], option()),
            2 => code[1] = call(Op::Wrap, vec![pair()], pair()),
            3 => code[4] = call(Op::Convert, vec![option()], pair()),
            4 => code[n - 2] = call(Op::Field("0".into()), vec![pair()], view()),
            5 => code[n - 2] = call(Op::Field("1".into()), vec![], view()),
            6 => code[n - 2] = call(Op::Field("1".into()), vec![pair()], Ty::U32),
            7 => code[n - 1] = Set(4),
            8 => code[n - 3] = Get(2),
            _ => code.insert(4, Get(2)),
        }
        assert_eq!(rewrite(code.clone(), true), code);
    }
}

#[test]
fn both_outputs_cannot_overwrite_the_same_slot_in_reverse_order() {
    let t = Ty::Tuple(vec![view(), view()]);
    let types = [t.clone(), view()];
    let code = vec![
        call(Op::Pack(vec![]), vec![view(), view()], t.clone()),
        Set(0),
        Get(0),
        call(Op::Field("0".into()), vec![t.clone()], view()),
        Set(1),
        Get(0),
        call(Op::Field("1".into()), vec![t], view()),
        Set(1),
    ];
    let space = Space {
        enabled: true,
        ..Space::default()
    };
    let mut plan = Local {
        types: &types,
        uses: vec![2, 0],
        argc: 0,
        space: &space,
    };
    assert!(plan.split(&code).is_none());
    let mut changed = code;
    changed[4] = Step::Drop;
    assert_eq!(plan.split(&changed), Some((8, [Set(1), Step::Drop])));
    plan.argc = 1;
    assert!(plan.split(&changed).is_none());
}
