use super::*;

#[test]
fn an_opaque_collection_operation_does_not_assume_membership() {
    let mut map = Value::atom(
        Ty::Map(Box::new(Ty::U32), Box::new(Ty::U32)),
        Int::new_const("opaque_map"),
    );
    map.term = Rc::new(Term::Collection("opaque".into(), vec![], Int::from(1)));
    let lookup = contains(&map, &Value::constant(Ty::U32, "1"));
    let solver = z3::Solver::new();
    assert_eq!(
        solver.check_assumptions(&[lookup.clone()]),
        z3::SatResult::Sat
    );
    assert_eq!(
        solver.check_assumptions(&[lookup.not()]),
        z3::SatResult::Sat
    );
}

#[test]
fn a_shared_choice_graph_has_bounded_observation_cost() {
    let ty = Ty::Map(Box::new(Ty::U32), Box::new(Ty::U32));
    let mut left = Value::atom(ty.clone(), Int::new_const("left"));
    let mut right = Value::atom(ty, Int::new_const("right"));
    for i in 0..50 {
        let flag = Bool::new_const(format!("branch_{i}"));
        (left, right) = (
            Value::choose(&flag, &left, &right),
            Value::choose(&flag, &right, &left),
        );
    }
    let key = Value::constant(Ty::U32, "0");
    let mut budget = VISITS;
    let _ = length(&left, &mut budget);
    assert_eq!(budget, 0);
    let mut budget = VISITS;
    let _ = membership(&right, &key, &mut budget);
    assert_eq!(budget, 0);
    let mut budget = VISITS;
    let item = item_at(&left, &key, &Ty::U32, &mut budget);
    assert_eq!(budget, 0);
    let solver = z3::Solver::new();
    assert_eq!(
        solver.check_assumptions(&[item.raw.eq(42)]),
        z3::SatResult::Sat
    );
    assert_eq!(
        solver.check_assumptions(&[item.raw.ne(42)]),
        z3::SatResult::Sat
    );
}

#[test]
fn a_doubled_vector_keeps_its_length_after_the_projection_budget_is_exhausted() {
    let ty = Ty::Vec(Box::new(Ty::U32));
    let mut v = Value::atom(ty.clone(), Int::from(1));
    for i in 1..=22 {
        let term = Term::Collection(
            "vec_append".into(),
            vec![v.clone(), v],
            Int::from(1u32 << i),
        );
        v = Value {
            ty: ty.clone(),
            raw: Int::from(i),
            term: Rc::new(term),
        };
    }
    let count = length_value(&v, &mut 512);
    assert_eq!(count.raw.as_u64(), Some(1 << 22));
}
