use super::*;

#[test]
fn reject_guards_outside_the_univariate_comparison_language() {
    let x = Int::new_const("arg");
    let y = Int::new_const("other");
    assert!(boundaries(&[Bool::new_const("flag")], &x, u32::MAX.into()).is_none());
    assert!(boundaries(&[x.gt(&y)], &x, u32::MAX.into()).is_none());
    assert!(boundaries(&[x.lt(-1)], &x, u32::MAX.into()).is_none());
    assert!(boundaries(&[y.eq(0)], &x, u32::MAX.into()).is_none());
    assert!(boundaries(&vec![x.eq(0); 129], &x, u32::MAX.into()).is_none());
}

#[test]
fn endpoints_never_wrap_or_create_an_out_of_domain_input() {
    let x = Int::new_const("arg");
    let top = Int::from_u64(u64::MAX);
    assert_eq!(
        boundaries(&[top.eq(&x), x.ge(0)], &x, u64::MAX.into()).unwrap(),
        [0, 1, u128::from(u64::MAX)]
    );
    assert_eq!(boundaries(&[x.lt(&top)], &x, u32::MAX.into()).unwrap(), [0]);
}

#[test]
fn boolean_equalities_do_not_partition_unsigned_integers() {
    let condition = Bool::new_const("enabled").eq(Bool::new_const("enabled2"));
    assert!(boundaries(&[condition], &Int::new_const("n"), u32::MAX.into()).is_none());
}

#[test]
fn compound_decisions_retain_all_boundaries_before_negation() {
    let x = Int::new_const("n");
    let test = Bool::and(&[x.ge(5), Bool::or(&[x.eq(7), x.lt(10)])]).not();
    assert_eq!(
        boundaries(&[test], &x, 20).unwrap(),
        [0, 5, 6, 7, 8, 10, 11]
    );
}

#[test]
fn an_ordering_partition_must_resolve_every_test_under_every_order() {
    let args = ["x", "y", "extra"].map(|n| Value::atom(Ty::I32, Int::new_const(n)));
    let [x, y, z] = args.each_ref().map(|v| &v.raw);
    let tests = [
        x.lt(y),
        y.eq(x),
        y.lt(x),
        x.ge(y),
        Bool::or(&[x.lt(y), x.eq(y)]),
    ];
    let cases = three_way(&tests, &args).unwrap();
    assert_eq!(cases.len(), 3);
    for c in cases {
        let v = c.decisions.into_iter().map(|(_, v)| v).collect::<Vec<_>>();
        assert_eq!(v[..3].iter().filter(|e| **e).count(), 1);
        assert_eq!(v[3], !v[0]);
        assert_eq!(v[4], !v[2]);
    }
    assert!(three_way(&[x.lt(y), y.eq(z)], &args).is_none());
    assert!(three_way(&[x.ge(2), x.lt(3)], &args).is_none());
    let p = Bool::new_const("p");
    let q = Bool::new_const("q");
    assert!(three_way(&[p.eq(&q)], &args).is_none());
    let mut test = x.eq(y);
    for _ in 0..130 {
        test = test.not();
    }
    assert!(three_way(&[test], &args).is_none());
}

#[test]
fn fixing_a_discriminant_preserves_every_possible_payload_branch() {
    let args = ["kind", "x", "y"].map(|n| Value::atom(Ty::U32, Int::new_const(n)));
    let [kind, x, y] = args.each_ref().map(|v| &v.raw);
    let active = kind.eq(1);
    let frozen = kind.eq(2);
    let live = Bool::or(&[&active, &frozen]);
    let payload = live.ite(x, &Int::from(0));
    let tests = [active, frozen, live.not(), payload.lt(y), x.lt(y)];
    let cases = mixed(&tests, &args, &Ty::U32).unwrap();
    // Active and frozen each have two possible comparisons. Closed
    // intervals retain both independent tests, including impossible rows.
    assert_eq!(cases.len(), 12);
    for case in cases {
        let bits = case
            .decisions
            .into_iter()
            .map(|(_, b)| b)
            .collect::<Vec<_>>();
        assert_eq!(bits[..3].iter().filter(|b| **b).count(), 1);
        if !bits[2] {
            assert_eq!(bits[3], bits[4]);
        }
    }
    assert!(mixed(&tests[2..], &args, &Ty::U32).is_none());
    assert!(mixed(
        &[
            kind.eq(1),
            kind.eq(2),
            x.lt(y),
            y.gt(42),
            x.gt(42),
            kind.lt(x)
        ],
        &args,
        &Ty::U32
    )
    .is_none());
    assert!(mixed(
        &[
            kind.eq(1),
            kind.eq(2),
            kind.eq(3),
            kind.eq(4),
            x.gt(44),
            y.gt(11)
        ],
        &args,
        &Ty::U32
    )
    .is_none());
}

#[test]
fn equality_keeps_one_payload_value_only_on_the_tied_branch() {
    let args =
        ["kind", "initial", "requested"].map(|name| Value::atom(Ty::U32, Int::new_const(name)));
    let [kind, initial, requested] = args.each_ref().map(|v| &v.raw);
    let active = kind.eq(1);
    let frozen = kind.eq(2);
    let balance = active.ite(initial, &Int::from(0));
    let tests = [active, frozen, requested.gt(balance), requested.lt(initial)];
    let cases = mixed(&tests, &args, &Ty::U32).unwrap();
    let mut observed = std::collections::BTreeSet::new();
    for case in cases.iter().filter(|c| c.decisions[0].1) {
        let gt = case.decisions[2].1;
        let lt = case.decisions[3].1;
        let same =
            substitute(requested, &case.substitutions) == substitute(initial, &case.substitutions);
        observed.insert((lt, same, gt));
    }
    assert_eq!(
        observed,
        std::collections::BTreeSet::from([
            (true, false, false),
            (false, true, false),
            (false, false, true)
        ])
    );
    // Six discriminant ranges times three orders exceed the finite
    // source projection budget. Never silently drop the final interval.
    let many = [
        kind.eq(1),
        kind.eq(2),
        kind.eq(3),
        kind.eq(4),
        requested.lt(initial),
        requested.gt(initial),
    ];
    assert!(mixed(&many, &args, &Ty::U32).is_none());
}

// Check the projection independently of the source tactic. Every valid
// input needs a matching row including its endpoint interval, actual tests
// and any equalities used to replace a mathematical input.
#[test]
fn mixed_projection_covers_every_discriminant_and_each_payload_order() {
    use z3::{SatResult, Solver};
    let args = ["kind", "balance", "requested"].map(|id| Value::atom(Ty::U32, Int::new_const(id)));
    let [kind, balance, requested] = args.each_ref().map(|v| &v.raw);
    let active = kind.eq(1);
    let frozen = kind.eq(2);
    let visible = any(&[active.clone(), frozen.clone()]);
    let original = visible.ite(balance, &Int::from(0));
    let tests = [
        active.clone(),
        frozen,
        visible,
        requested.gt(&original),
        requested.lt(balance),
    ];
    let cases = mixed(&tests, &args, &Ty::U32).unwrap();
    let covered = |case: &Case| {
        assert_eq!(case.decisions.len(), tests.len());
        let (arg, lo, hi) = case.range.as_ref().unwrap();
        let mut guard = vec![arg.ge(*lo as i64), arg.le(*hi as i64)];
        for ((condition, expected), input) in case.decisions.iter().zip(&tests) {
            assert_eq!(condition, input);
            guard.push(condition.eq(boolean(*expected)));
        }
        guard.extend(case.substitutions.iter().map(|(a, b)| a.eq(b)));
        all(&guard)
    };
    let solver = Solver::new();
    for arg in [kind, balance, requested] {
        solver.assert(arg.ge(0));
        solver.assert(arg.le(u32::MAX as i64));
    }
    solver.push();
    solver.assert(any(&cases.iter().map(covered).collect::<Vec<_>>()).not());
    assert_eq!(solver.check(), SatResult::Unsat);
    solver.pop(1).unwrap();
    // Omitting the specialized tie must lose real inputs.
    let remaining = cases
        .iter()
        .filter(|c| c.substitutions.is_empty() || !c.decisions[0].1)
        .map(covered)
        .collect::<Vec<_>>();
    solver.assert(any(&remaining).not());
    assert_eq!(solver.check(), SatResult::Sat);
    let example = solver.get_model().unwrap();
    assert_eq!(example.eval(kind, true).unwrap().as_u64(), Some(1));
    assert_eq!(example.eval(balance, true), example.eval(requested, true));
}

#[test]
fn a_precondition_discards_only_provably_excluded_unsigned_orders() {
    let args = ["start", "end", "len"].map(|n| Value::atom(Ty::U32, Int::new_const(n)));
    let [start, end, len] = args.each_ref().map(|v| &v.raw);
    let tests = [start.lt(end), start.eq(end), start.le(end)];
    let allowed = all(&[start.le(end), end.lt(len)]);
    let cases = ordered(&tests, &args, std::slice::from_ref(&allowed)).unwrap();
    assert_eq!(cases.len(), 2);
    let covered = cases
        .iter()
        .map(|case| {
            let mut terms = case
                .decisions
                .iter()
                .map(|(test, bit)| test.eq(boolean(*bit)))
                .collect::<Vec<_>>();
            terms.extend(case.substitutions.iter().map(|(a, b)| a.eq(b)));
            all(&terms)
        })
        .collect::<Vec<_>>();
    let solver = z3::Solver::new();
    solver.assert(&allowed);
    solver.assert(any(&covered).not());
    assert_eq!(solver.check(), z3::SatResult::Unsat);
    assert_eq!(ordered(&tests, &args, &[end.lt(len)]).unwrap().len(), 3);
    assert!(ordered(&tests, &args, &[boolean(false)]).is_none());
}
