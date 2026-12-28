//! Unit result elision is permitted only at an explicit consumer.
use super::*;

fn arm(level: u32) -> Code {
    let mut code = Expr::void().code;
    code.push(Step::Leave(level));
    code
}
#[test]
fn the_exact_unit_pair_and_a_discarded_destination_are_both_required() {
    let unit = Expr::void().code;
    let leave = arm(1);
    let drop = Some(&Step::Drop);
    let blocks = [(2, true), (4, false)];
    let op = |a: &Code, b: &Code, next| conditional(a, b, next, &blocks, 7);
    assert_eq!(op(&leave, &unit, drop), Some((false, 5)));
    assert_eq!(op(&unit, &leave, drop), Some((true, 5)));
    assert_eq!(op(&unit, &arm(0), drop), None);
    assert_eq!(op(&arm(2), &unit, drop), None);
    assert_eq!(op(&leave, &unit, None), None);
    for bad in [
        Expr::literal(Ty::Void, "00").code,
        Expr::literal(Ty::U32, 0).code,
        vec![Step::Get(0)],
    ] {
        assert_eq!(op(&bad, &leave, drop), None);
        assert_eq!(op(&leave, &bad, drop), None);
    }
    for invert in [false, true] {
        let mut c = vec![];
        restore(&mut c, &blocks, 7, 5, invert).unwrap();
        let Step::If(a, b) = &c[0] else {
            unreachable!()
        };
        assert_eq!(c[1], Step::Drop);
        assert_eq!(op(a, b, drop), Some((invert, 5)));
    }
    for d in [0, 1, 3, 6] {
        assert!(restore(&mut vec![], &blocks, 7, d, false).is_err());
    }
}
fn test_loop(invert: bool, inline: bool, extra: bool) -> Program {
    let mut p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(a:u32,b:u32)->u32{a}",
    )
    .unwrap();
    let c = &mut p.methods[0].code;
    assert_eq!(c.pop(), Some(Step::Get(0)));
    let cmp = vec![
        Step::Get(0),
        Step::Get(1),
        Step::Call(Call {
            op: Op::Arithmetic("<".into()),
            args: vec![Ty::U32, Ty::U32],
            ret: Ty::Bool,
        }),
    ];
    let mut body = if inline {
        cmp.clone()
    } else {
        Expr::literal(Ty::Bool, 1).code
    };
    let mut quit = arm(0);
    if extra {
        quit.splice(..0, [Step::Get(1), Step::Set(0)]);
    }
    let keep = Expr::void().code;
    body.push(if invert {
        Step::If(keep, quit)
    } else {
        Step::If(quit, keep)
    });
    body.push(Step::Drop);
    body.extend(Expr::void().code);
    c.extend([
        Step::Block(vec![Step::Bounded(cmp, body, 2)]),
        Step::Drop,
        Step::Get(0),
    ]);
    p
}
#[test]
fn a_discarded_break_value_still_evaluates_checked_arithmetic() {
    let mut p = test_loop(false, false, false);
    let code = &mut p.methods[0].code;
    let [.., Step::Block(inner), Step::Drop, Step::Get(0)] = code.as_mut_slice() else {
        panic!("expected a discarded loop")
    };
    let [Step::Bounded(_, body, _)] = inner.as_mut_slice() else {
        panic!()
    };
    let exit = body
        .iter_mut()
        .find_map(|s| match s {
            Step::If(yes, _) => Some(yes),
            _ => None,
        })
        .unwrap();
    // Dropping the result must not elide a possible overflow trap.
    *exit = vec![
        Step::Get(0),
        Step::Get(1),
        Step::Call(Call {
            op: Op::Arithmetic("+".into()),
            args: vec![Ty::U32, Ty::U32],
            ret: Ty::U32,
        }),
        Step::Leave(0),
    ];
    let original = code.clone();
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original);
}

#[test]
fn conditional_and_effectful_leaves_recover_the_exact_source_loop() {
    for invert in [false, true] {
        for inline in [false, true] {
            for extra in [false, true] {
                let mut p = test_loop(invert, inline, extra);
                let original = p.methods[0].code.clone();
                let (bytes, layout) = encode(&p).unwrap();
                assert_eq!(
                    layout.sites[0]
                        .iter()
                        .any(|site| matches!(site.action, Action::ExitPredicate(_))),
                    inline && !extra
                );
                if extra {
                    // The effectful arm cannot become a conditional branch,
                    // but its final unit carries no data to a void block.
                    let folded = layout.sites[0]
                        .iter()
                        .filter(|s| matches!(s.action, Action::Fold(Fold::Constant(_))))
                        .count();
                    assert!(folded >= 2, "the exit and loop tail both drop their units");
                }
                lift::decode(&mut p, &bytes).unwrap();
                assert_eq!(p.methods[0].code, original);
            }
        }
    }
}
