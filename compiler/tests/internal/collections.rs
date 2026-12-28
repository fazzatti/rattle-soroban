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
        solver.check_assumptions(std::slice::from_ref(&lookup)),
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
    assert_eq!(VISITS - budget, 99);
    let mut budget = VISITS;
    let _ = membership(&right, &key, &mut budget);
    assert_eq!(budget, 0);
    let mut budget = VISITS;
    let item = item_at(&left, &key, &Ty::U32, &mut budget);
    assert_eq!(VISITS - budget, 101);
    let _ = item_at(&left, &key, &Ty::U32, &mut 4);
    let _ = length(&left, &mut 4);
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
            local_bits: None,
        };
    }
    let count = length_value(&v, &mut 512);
    assert_eq!(count.raw.as_u64(), Some(1 << 22));
}

#[test]
fn returning_errors_preserves_only_the_successful_payload() {
    let ty = Ty::Result(Box::new(Ty::U32), Box::new(Ty::Error));
    let error = |code: i64| Value {
        ty: ty.clone(),
        raw: Int::from(-code),
        term: Rc::new(Term::Failure),
        local_bits: None,
    };
    let success = |x: i64| Value {
        ty: ty.clone(),
        raw: Int::from(x),
        term: Rc::new(Term::Wrapped(Value::constant(Ty::U32, &x.to_string()))),
        local_bits: None,
    };
    let a = Bool::new_const("first_error");
    let b = Bool::new_const("second_error");
    let both = Value::choose(&a, &error(1), &error(2));
    assert!(matches!(both.term.as_ref(), Term::Failure));
    let result = Value::choose(&b, &success(7), &both);
    let nested = Value::choose(&a, &error(3), &result);
    let Term::Stored(guard, payload) = nested.term.as_ref() else {
        panic!("lost payload")
    };
    let check = z3::Solver::new();
    check.assert(any(&[
        guard.xor(all(&[a.not(), b.clone()])),
        payload.raw.ne(7),
        nested
            .raw
            .ne(a.ite(&Int::from(-3), &b.ite(&Int::from(7), &Int::from(-2)))),
    ]));
    assert_eq!(check.check(), z3::SatResult::Unsat);
    let mixed = Value::choose(&b, &result, &success(8));
    assert!(matches!(mixed.term.as_ref(), Term::Input));
}

#[test]
fn byte_lengths_follow_the_selected_branch_and_fixed_width_survives_an_opaque_handle() {
    let bytes = |data: &[u8], handle: i64| Value {
        ty: Ty::Bytes,
        raw: Int::from(handle),
        term: Rc::new(Term::Bytes(data.to_vec())),
        local_bits: None,
    };
    let flag = Bool::new_const("include_prefix");
    let choice = Value::choose(&flag, &bytes(&[0, 1, 2], 1), &bytes(&[1, 2], 2));
    let solver = z3::Solver::new();
    let expected = flag.ite(&Int::from(3), &Int::from(2));
    assert_eq!(
        solver.check_assumptions(&[len(&choice).ne(&expected)]),
        z3::SatResult::Unsat
    );
    // At the expansion limit the proof must not select either branch.
    let opaque = length(&choice, &mut 0);
    for n in [2, 3] {
        assert_eq!(
            solver.check_assumptions(&[opaque.eq(n)]),
            z3::SatResult::Sat
        );
    }
    let fixed = Value::atom(Ty::BytesN(32), Int::new_const("opaque_id"));
    assert_eq!(length(&fixed, &mut 0).as_u64(), Some(32));
}

#[test]
fn a_symbol_keeps_its_measured_width_after_a_choice_and_a_zero_budget() {
    // A Symbol length is a separate scalar, unrelated to the host handle.
    let width = Value::atom(Ty::U32, Int::new_const("symbol_width"));
    let symbol = Value {
        ty: Ty::Symbol,
        raw: Int::new_const("symbol_object"),
        term: Rc::new(Term::Symbol(width.clone())),
        local_bits: None,
    };
    assert_eq!(length(&symbol, &mut 0), width.raw);
    let mut long = symbol.clone();
    long.raw = Int::new_const("second_symbol");
    long.term = Rc::new(Term::Symbol(Value::constant(Ty::U32, "10")));
    let flag = Bool::new_const("short");
    let choice = Value::choose(&flag, &symbol, &long);
    let expected = flag.ite(&width.raw, &Int::from(10));
    assert_eq!(
        z3::Solver::new().check_assumptions(&[len(&choice).ne(&expected)]),
        z3::SatResult::Unsat
    );
}

#[test]
fn a_limited_walk_cannot_certify_a_lazy_vector_before_reaching_its_source() {
    let input = Value::atom(Ty::Vec(Box::new(Ty::Val)), Int::new_const("raw_vector"));
    let view = vector_view(&input, &Ty::Vec(Box::new(Ty::U32)));
    let mut reads = Reads::default();
    let zero = Value::constant(Ty::U32, "0");
    let item = lookup(&view, &zero, &Ty::U32, &mut 0, &mut reads);
    assert!(reads.checked_view);
    let solver = z3::Solver::new();
    for condition in [item.raw.eq(0), item.raw.ne(0)] {
        assert_eq!(solver.check_assumptions(&[condition]), z3::SatResult::Sat);
    }
}

#[test]
fn a_checked_pair_requires_two_actual_words_and_exact_inverse_types() {
    let ty = Ty::Tuple(vec![Ty::U32, Ty::Bool]);
    let word = |value: Value| Value {
        ty: Ty::Val,
        term: Rc::new(Term::Wrapped(value)),
        raw: Int::fresh_const("entry"),
        local_bits: None,
    };
    let key = Value::constant(Ty::U32, "1");
    let flag = Value::constant(Ty::Bool, "1");
    let pair = |key, value| Value {
        ty: Ty::Tuple(vec![Ty::Val, Ty::Val]),
        term: Rc::new(Term::Record(vec![("0".into(), key), ("1".into(), value)])),
        raw: Int::fresh_const("pair"),
        local_bits: None,
    };
    let valid = pair(word(key.clone()), word(flag.clone()));
    let values = checked_pair(&valid, &ty).unwrap();
    assert_eq!((&values[0].ty, &values[1].ty), (&Ty::U32, &Ty::Bool));
    // A tagged U32 and true may share the mathematical value 1.
    // Neither a mismatched tag nor an unboxed proof term is evidence.
    assert!(checked_pair(&pair(word(flag.clone()), word(key.clone())), &ty).is_none());
    assert!(checked_pair(&pair(key, word(flag)), &ty).is_none());
    assert!(checked_pair(&valid, &Ty::Tuple(vec![Ty::U32])).is_none());
}

#[test]
fn typed_width_survives_an_exhausted_choice_without_selecting_the_contents() {
    let item = |name| Value::atom(Ty::BytesN(32), Int::new_const(name));
    let choice = Value::choose(
        &Bool::new_const("choose_value"),
        &item("first_digest"),
        &item("second_digest"),
    );
    assert!(matches!(&*choice.term, Term::Choice(..)));
    let observed = length(&choice, &mut 0);
    let solver = z3::Solver::new();
    assert_eq!(
        solver.check_assumptions(&[observed.ne(32)]),
        z3::SatResult::Unsat
    );
    let index = Value::constant(Ty::U32, "0");
    let byte = item_at(&choice, &index, &Ty::U32, &mut 0);
    for n in [0, 255] {
        assert_eq!(
            solver.check_assumptions(&[byte.raw.eq(n)]),
            z3::SatResult::Sat
        );
    }
}

#[test]
fn a_raw_map_coordinate_preserves_the_tag_but_not_a_previous_guest_handle() {
    let ty = Ty::Tuple(vec![Ty::Val, Ty::Val]);
    let mut pair = Value::atom(ty.clone(), Int::fresh_const("entry"));
    // A pair of unknown provenance may not be decomposed as known words.
    assert!(checked_pair(&pair, &ty).is_none());
    let word = |bits: u64| Value {
        ty: Ty::Val,
        raw: Int::fresh_const("word"),
        term: Rc::new(Term::Wire(Int::from(bits))),
        local_bits: Some(Int::from(bits)),
    };
    let bits = (7u64 << 32) | Ty::Bytes.tag().unwrap() as u64;
    pair.term = Rc::new(Term::Record(vec![
        ("0".into(), word(2)),
        ("1".into(), word(bits)),
    ]));
    let fields = checked_pair(&pair, &ty).unwrap();
    let program =
        crate::soroban::build("#![dialect(Rust)] #[contract] pub fn echo(x:Val)->Val{x}").unwrap();
    let mut x = Execution::new(&program, &program.methods[0], None, None);
    let immediate = x.payload(&fields[0]);
    let object = x.payload(&fields[1]);
    let solver = z3::Solver::new();
    solver.assert(all(&x.domain));
    assert_eq!(
        solver.check_assumptions(&[immediate.ne(2)]),
        z3::SatResult::Unsat
    );
    assert_eq!(
        solver.check_assumptions(&[object.modulo(256).ne(Ty::Bytes.tag().unwrap())]),
        z3::SatResult::Unsat
    );
    assert_eq!(
        solver.check_assumptions(&[object.ne(bits)]),
        z3::SatResult::Sat
    );
}

#[test]
fn checked_reads_distinguish_record_tags_and_forward_unknown_sdk_error_codes() {
    let program = crate::soroban::build(
        r#"#![no_std]
        use soroban_sdk::*;
        #[contracttype] struct Row { pub n:u32 }
        #[contracttype] struct Pair(pub u32, pub u32);
        #[contracterror] #[repr(u32)] enum Problem { Bad = 1 }
        #[contract] pub struct Table;
        #[contractimpl] impl Table { pub fn echo(x:Val)->Val{x} }"#,
    )
    .unwrap();
    let mut x = Execution::new(&program, &program.methods[0], None, None);
    let live = boolean(true);
    let wrong = x.convert(&Value::constant(Ty::Bool, "1"), &Ty::Val, &live, false);
    for name in ["Row", "Pair"] {
        x.trial = Some(vec![]);
        x.convert(&wrong, &Ty::Named(name.into()), &live, false);
        let accepted = all(&x.trial.take().unwrap());
        assert_eq!(
            z3::Solver::new().check_assumptions(&[accepted]),
            z3::SatResult::Unsat
        );
    }
    // A generic SDK Error accepts every contract code. Preserve its full
    // word, even when no local error enum declares that number.
    let original = (47u64 << 32) | 3;
    let error = Value::atom(Ty::Error, Int::from(original));
    let wire = x.convert(&error, &Ty::Val, &live, false);
    let specific = Ty::Result(Box::new(Ty::Val), Box::new(Ty::Named("Problem".into())));
    x.trial = Some(vec![]);
    x.convert(&wire, &specific, &live, false);
    let accepted = all(&x.trial.take().unwrap());
    let reply = Ty::Result(Box::new(Ty::Val), Box::new(Ty::Error));
    let value = x.convert(&wire, &reply, &live, false);
    let payload = function("unbox_Error", std::slice::from_ref(&value));
    let solver = z3::Solver::new();
    solver.assert(all(&x.domain));
    assert_eq!(solver.check(), z3::SatResult::Sat);
    assert_eq!(solver.check_assumptions(&[accepted]), z3::SatResult::Unsat);
    assert_eq!(
        solver.check_assumptions(&[any(&[value.present(), payload.ne(original)])]),
        z3::SatResult::Unsat
    );
}

#[test]
fn a_transition_cannot_carry_an_unchecked_map_across_the_back_edge() {
    let program =
        crate::soroban::build("#![dialect(Rust)] #[contract] pub fn echo(x:Val)->Val{x}").unwrap();
    let mut x = Execution::new(&program, &program.methods[0], None, None);
    let ty = Ty::Map(Box::new(Ty::Address), Box::new(Ty::I128));
    let map = x.fresh(&ty, "external_map");
    let key = x.fresh(&Ty::Address, "observed");
    x.policy_value(&map, &key, &Ty::I128, &boolean(true));
    let check = x.obligations.last().unwrap();
    assert!(check.label.contains("decodable values"));
    let solver = z3::Solver::new();
    solver.assert(all(&x.domain));
    // A malformed value is possible. A missing key imposes no decode.
    assert_eq!(
        solver.check_assumptions(&[check.holds.not()]),
        z3::SatResult::Sat
    );
    assert_eq!(
        solver.check_assumptions(&[check.holds.not(), contains(&map, &key).not()]),
        z3::SatResult::Unsat
    );
}
