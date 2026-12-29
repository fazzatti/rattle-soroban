use super::*;

#[test]
fn a_limited_ledger_read_preserves_the_checked_conversion() {
    let program =
        crate::soroban::build("#![dialect(Rust)] #[contract] pub fn echo(x:Val)->Val{x}").unwrap();
    let mut x = Execution::new(&program, &program.methods[0], None, None);
    let active = boolean(true);
    let flag = Bool::new_const("use_number");
    let n = Value::constant(Ty::U32, "9");
    let good = x.convert(&n, &Ty::Val, &active, false);
    let bad = x.convert(&Value::boolean(boolean(true)), &Ty::Val, &active, false);
    let slot = Value::choose(&flag, &good, &bad);

    // With no budget, both a decode failure and a successful read
    // must remain possible. In particular the guard cannot disappear.
    let mut budget = 0;
    let limited = x.stored_word(&slot, &Ty::U32, &active, &mut budget);
    let accepts = all(&x.guards);
    let solver = z3::Solver::new();
    solver.assert(all(&x.domain));
    assert_eq!(
        solver.check_assumptions(&[accepts.not()]),
        z3::SatResult::Sat
    );
    assert_eq!(
        solver.check_assumptions(&[flag.clone(), accepts.clone(), limited.eq(&n)]),
        z3::SatResult::Sat
    );
    assert_eq!(
        solver.check_assumptions(&[flag.clone(), accepts, limited.eq(&n).not()]),
        z3::SatResult::Unsat
    );

    x.guards.clear();
    let mut budget = 1;
    let exact = x.stored_word(&slot, &Ty::U32, &active, &mut budget);
    assert_eq!(budget, 0);
    solver.assert(all(&x.domain));
    assert_eq!(
        solver.check_assumptions(&[all(&x.guards).ne(&flag)]),
        z3::SatResult::Unsat
    );
    assert_eq!(
        solver.check_assumptions(&[flag, exact.eq(&n).not()]),
        z3::SatResult::Unsat
    );
}

#[test]
fn a_byte_view_keeps_the_last_stored_word_and_its_guard_in_both_directions() {
    let array = |n| Ty::Array(Box::new(Ty::U8), n);
    let present = Bool::new_const("byte_key_exists");
    let raw = Int::new_const("byte_handle");
    for n in [0, 4, 257] {
        let wire = Ty::BytesN(n);
        let bytes = Value::atom(wire.clone(), raw.clone());
        let mut entry = Value::atom(
            wire.clone().optional(),
            present.ite(&Int::from(97), &Int::from(0)),
        );
        entry.term = Rc::new(Term::Stored(present.clone(), bytes.clone()));
        for ty in [array(n), wire] {
            entry = entry.stored_byte_view(&ty.clone().optional()).unwrap();
            let Term::Stored(guard, value) = &*entry.term else {
                panic!()
            };
            assert_eq!(value.ty, ty);
            assert_eq!(value.raw, raw);
            assert!(Rc::ptr_eq(&value.term, &bytes.term));
            assert_eq!(guard, &present);
            let solver = z3::Solver::new();
            solver.assert(entry.present().xor(&present));
            assert_eq!(solver.check(), z3::SatResult::Unsat);
        }
        for wrong in [
            array(n + 1).optional(),
            Ty::Array(Box::new(Ty::I8), n).optional(),
            Ty::Bytes.optional(),
            array(n),
        ] {
            assert!(entry.stored_byte_view(&wrong).is_none());
        }
        // A successful typed write keeps its exact bytes. Both an
        // absent payload and a mismatched element type take the ordinary
        // conservative conversion path.
        let mut outer = Value::constant(Ty::BytesN(n).optional(), "97");
        assert!(outer.stored_byte_view(&array(n).optional()).is_none());
        outer.term = Rc::new(Term::Wrapped(bytes.clone()));
        for ty in [array(n), Ty::BytesN(n)] {
            outer = outer.stored_byte_view(&ty.clone().optional()).unwrap();
            let Term::Wrapped(value) = &*outer.term else {
                panic!()
            };
            assert_eq!(value.ty, ty);
            assert_eq!(value.raw, raw);
            assert!(Rc::ptr_eq(&value.term, &bytes.term));
            assert_eq!(outer.raw.as_i64(), Some(97));
        }
        outer.term = Rc::new(Term::Wrapped(Value::atom(Ty::Bytes, raw.clone())));
        assert!(outer.stored_byte_view(&array(n).optional()).is_none());
        entry.term = Rc::new(Term::Stored(present.clone(), Value::void()));
        assert!(entry.stored_byte_view(&array(n).optional()).is_none());
    }
}

#[test]
fn mixed_local_and_opaque_replies_keep_the_wire_tag_of_the_selected_branch() {
    let p =
        crate::soroban::build("#![dialect(Rust)] #[contract] pub fn echo(x:Val)->Val{x}").unwrap();
    let x = Execution::new(&p, &p.methods[0], None, None);
    let bits = Int::new_const("local_word");
    let mut exact = Value::atom(Ty::Val, Int::new_const("local_value"));
    exact.term = Rc::new(Term::Wire(bits.clone()));
    exact.local_bits = Some(bits.clone());
    let opaque = Value::atom(Ty::Val, Int::new_const("callee_value"));
    let local = Bool::new_const("local");
    let chosen = Value::choose(&local, &exact, &opaque);

    // The graph is shared. Expanding each path of these swaps would
    // visit more than 256 conditional values. Limit the expansion, but
    // preserve the exact result for the independent first branch.
    let (mut a, mut b) = (exact.clone(), opaque.clone());
    for i in 0..9 {
        let flip = Bool::new_const(format!("flip_{i}"));
        (a, b) = (Value::choose(&flip, &b, &a), Value::choose(&flip, &a, &b));
    }
    let deep = Value::choose(&local, &exact, &a);
    for (tag, test) in [(Ty::Void, bits.eq(2)), (Ty::Error, bits.modulo(256).eq(3))] {
        let solver = z3::Solver::new();
        let remote = x.has_wire_tag(&opaque, &tag);
        let selected = x.has_wire_tag(&chosen, &tag);
        let limited = x.has_wire_tag(&deep, &tag);
        assert_eq!(
            solver.check_assumptions(&[selected.ne(local.ite(&test, &remote))]),
            z3::SatResult::Unsat
        );
        assert_eq!(
            solver.check_assumptions(&[local.clone(), limited.ne(&test)]),
            z3::SatResult::Unsat
        );
        // Neither tag can be assumed for an unmaterialized reply.
        for outcome in [selected.clone(), selected.not()] {
            assert_eq!(
                solver.check_assumptions(&[local.not(), outcome]),
                z3::SatResult::Sat
            );
        }
    }
}
