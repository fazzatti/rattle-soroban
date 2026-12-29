use super::*;

#[test]
fn a_different_slot_conditional_effect_or_explicit_fallback_cannot_be_shared() {
    let ty = Ty::LocalOption(Box::new(Ty::Val));
    let snapshot = Expr::one(ty.clone(), Step::Get(0));
    let first = outcomes::present(&snapshot);
    let second = Expr::call(
        Op::Arithmetic("==".into()),
        vec![first.clone(), flag(false)],
        Ty::Bool,
    );
    let fail = Expr::call(Op::Assert, vec![flag(false)], Ty::Bool);
    let build = |test, rest| select(first.clone(), flag(true), select(test, flag(false), rest));
    let good = build(second.clone(), fail.clone());
    assert!(root(&snapshot, 2, &good).is_some());
    let producer = outcomes::wrap(Expr::void().expect(&Ty::Val).unwrap(), &ty);
    assert!(root(&producer, 2, &good).is_none());
    assert!(root(&Expr::one(Ty::Bool, Step::Get(0)), 2, &good).is_none());
    // A changed outer binding, a side effect on a missed constructor
    // or an explicit fallback invalidate the group, even if the returned
    // scalar still has the right type.
    let other = Expr::one(ty, Step::Get(1));
    let wrong_slot = build(outcomes::present(&other), fail.clone());
    let effect = build(
        select(second.clone(), flag(true), fail.clone()),
        fail.clone(),
    );
    let otherwise = build(second, flag(true));
    let mut cast = good;
    cast.code.push(Step::Drop);
    cast.code.extend(flag(true).code);
    for changed in [wrong_slot, effect, otherwise, cast] {
        assert!(root(&snapshot, 2, &changed).is_none());
    }
}

#[test]
fn a_later_arm_cannot_resume_the_first_group_after_the_other_constructor() {
    let option = Expr::one(Ty::LocalOption(Box::new(Ty::Val)), Step::Get(0));
    let some = outcomes::present(&option);
    let none = Expr::call(
        Op::Arithmetic("==".into()),
        vec![some.clone(), flag(false)],
        Ty::Bool,
    );
    let matches_payload = Expr::one(Ty::Bool, Step::Get(1));
    let guarded = select(some.clone(), matches_payload, flag(false));
    let fail = Expr::call(Op::Assert, vec![flag(false)], Ty::Bool);
    let cases = |middle, last| {
        select(
            guarded.clone(),
            flag(true),
            select(middle, flag(false), select(last, flag(true), fail.clone())),
        )
    };
    assert!(root(&option, 3, &cases(some.clone(), none.clone())).is_some());
    assert!(root(&option, 3, &cases(none, some)).is_none());
}
