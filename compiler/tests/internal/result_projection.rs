//! The fast path must close over two immediate operands. A valid Result
//! type alone is insufficient, e.g. an SDK try-conversion has a raw Val
//! payload and a validity predicate instead of an eager constructor.
use super::*;

fn fresh(flag: Expr, payload: Expr, ok: Ty, err: Ty) -> Expr {
    Expr::call(
        Op::Pack(vec![]),
        vec![flag, payload],
        Ty::LocalResult(Box::new(ok), Box::new(err)),
    )
}

#[test]
fn only_a_closed_immediate_constructor_can_be_projected() {
    let yes = Expr::literal(Ty::Bool, 1);
    let value = Expr::one(Ty::U32, Step::Get(3));
    let keep = fresh(yes.clone(), value.clone(), Ty::U32, Ty::Bool);
    let projected = direct_projection(&keep, true).unwrap();
    assert_eq!(
        projected,
        wrap(
            Expr::call(Op::Check, vec![value.clone()], Ty::U32),
            &Ty::U32.optional()
        )
    );
    let drop = direct_projection(&keep, false).unwrap();
    assert_eq!(
        drop,
        prefix(
            vec![Step::Get(3), Step::Drop],
            absent(None, &Ty::Bool.optional())
        )
    );
    let wrong_word = Expr::one(Ty::Val, Step::Get(1));
    let accepts = Expr::call(Op::Accepts(Ty::U32), vec![wrong_word.clone()], Ty::Bool);
    for other in [
        fresh(accepts, wrong_word.clone(), Ty::U32, Ty::OpaqueError),
        fresh(yes.clone(), wrong_word, Ty::U32, Ty::OpaqueError),
        fresh(yes.clone(), value.clone(), Ty::Bool, Ty::U32),
        fresh(Expr::literal(Ty::Bool, 2), value, Ty::U32, Ty::U32),
        Expr::one(keep.ty.clone(), Step::Get(2)),
        Expr::literal(Ty::Bool, 1),
    ] {
        for select_ok in [false, true] {
            assert!(direct_projection(&other, select_ok).is_none(), "{other:?}");
        }
    }
    // A dead literal in the receiver and the constructor's *real* flag
    // form a valid program. Mistaking the former for the latter leaks n.
    let mut prefix_steps = yes.code;
    prefix_steps.push(Step::Drop);
    let wrapped = prefix(
        prefix_steps,
        absent(
            Some(Expr::one(Ty::U32, Step::Get(3))),
            &Ty::LocalResult(Box::new(Ty::U32), Box::new(Ty::U32)),
        ),
    );
    assert!(direct_projection(&wrapped, true).is_none());
    for step in [
        Step::Get(2),
        Step::Invoke("opaque".into()),
        Step::If(Expr::void().code, Expr::void().code),
        Step::Call(Call {
            op: Op::Check,
            args: vec![Ty::Bool],
            ret: Ty::Bool,
        }),
    ] {
        let mut changed = keep.clone();
        changed.code.insert(1, step);
        assert!(direct_projection(&changed, true).is_none());
    }
}

#[test]
fn a_possible_wide_object_keeps_its_ordinary_projection() {
    for (t, n, expected) in [
        (Ty::I64, -(1i128 << 55), true),
        (Ty::I64, -(1i128 << 55) - 1, false),
        (Ty::I128, (1i128 << 55) - 1, true),
        (Ty::I128, 1i128 << 55, false),
        (Ty::U64, (1i128 << 56) - 1, true),
        (Ty::U64, 1i128 << 56, false),
        (Ty::U128, i128::MAX, false),
    ] {
        let result = Ty::LocalResult(Box::new(t.clone()), Box::new(Ty::Bool));
        let constructor = wrap(Expr::literal(t.clone(), n), &result);
        let runtime = wrap(Expr::one(t, Step::Get(0)), &result);
        for select_ok in [false, true] {
            assert_eq!(
                direct_projection(&constructor, select_ok).is_some(),
                expected
            );
            assert!(direct_projection(&runtime, select_ok).is_none());
        }
    }
}

#[test]
fn conversion_failure_discards_the_producer_once_without_accessing_its_raw_payload() {
    let source = Expr::one(
        Ty::LocalResult(Box::new(Ty::U32), Box::new(conversions::CONVERSION_ERROR)),
        Step::Invoke("read_item".into()),
    );
    let marker = fallible::payload(&source, &conversions::CONVERSION_ERROR);
    assert_eq!(
        marker,
        prefix(
            vec![Step::Invoke("read_item".into()), Step::Drop],
            Expr::void().array_view(conversions::CONVERSION_ERROR)
        )
    );
    let success = fallible::payload(&source, &Ty::U32);
    assert_eq!(
        success,
        Expr::call(Op::Field("1".into()), vec![source.clone()], Ty::U32)
    );
    // An SDK Error *has* a category and a payload. The marker rule
    // cannot manufacture that error or discard its original code.
    let mut wide = source;
    wide.ty = Ty::LocalResult(Box::new(Ty::U64), Box::new(Ty::Error));
    assert_eq!(
        fallible::payload(&wide, &Ty::Error),
        Expr::call(Op::Field("1".into()), vec![wide], Ty::Error)
    );
}
