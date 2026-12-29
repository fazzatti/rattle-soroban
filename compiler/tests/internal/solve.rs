use super::*;

#[test]
fn archived_assertions_preserve_both_shared_terms_and_the_full_domain() {
    let x = Int::new_const("x");
    let y = Int::new_const("y");
    let mut shared = x.clone();
    for i in 1..=32 {
        shared = x.le(i).ite(&(&shared + i), &(&shared - i));
    }
    let mut assertions = vec![x.ge(0), x.le(64)];
    for i in 1..=80 {
        assertions.push(shared.le(&y + i));
    }
    for expected in [z3::SatResult::Sat, z3::SatResult::Unsat] {
        let serialized = archive(&assertions, "012345", "test", false).unwrap();
        assert!(serialized.starts_with("; test counterexample, wasm sha256 012345\n"));
        assert_eq!(serialized.matches("(check-sat)").count(), 1);
        assert!(serialized.len() < 30_000, "expanded the shared DAG");
        let parsed = Solver::new();
        parsed.load_smtlib2(serialized).unwrap();
        assert_eq!(parsed.check(), expected);
        let terms = parsed.get_assertions();
        assert_eq!(terms.len(), 1);
        let equivalence = Solver::new();
        equivalence.assert(terms[0].xor(all(&assertions)));
        assert_eq!(equivalence.check(), z3::SatResult::Unsat);
        assertions.push(x.gt(64));
    }
}

#[test]
fn a_stronger_query_may_only_close_a_proof_by_contradiction() {
    let x = Int::new_const("arg_index");
    let fits = x.le(4);
    let trap = x.gt(4);
    assert!(impossible(&all(&[fits.clone(), trap.clone()])).unwrap());
    // A spurious witness (x = 5) disappears in the complete domain.
    assert!(!impossible(&trap).unwrap());
    assert_eq!(
        solver(std::slice::from_ref(&fits), &trap).unwrap().check(),
        z3::SatResult::Unsat
    );
    // A real witness (x = 4) must still reach the counterexample path.
    assert_eq!(
        solver(&[fits], &x.ge(4)).unwrap().check(),
        z3::SatResult::Sat
    );
}

#[test]
fn unicode_candidates_preserve_congruence_for_unresolved_terms() {
    let x = Int::new_const("scalar");
    let lower = |word: Int| {
        function(
            "unicode_Lower",
            &[
                Value::atom(Ty::U32, word),
                Value::atom(Ty::U32, Int::from(0)),
            ],
        )
    };
    let tables = BTreeSet::from([(Unicode::Lower, 0), (Unicode::Properties, 0)]);
    let ground = lower(Int::from(0));
    let dynamic = lower(x.clone());
    let check = |premises: &[Bool]| {
        let sample = sample_lookups(all(premises), &tables, 1);
        solver(&[], &sample).unwrap().check()
    };
    assert_eq!(
        check(&[x.eq(0), ground.eq(0), dynamic.ne(0)]),
        z3::SatResult::Unsat
    );
    assert_eq!(
        check(&[x.eq(0), ground.eq(0), dynamic.eq(0)]),
        z3::SatResult::Sat
    );
    // A miss at the sampled byte leaves the original solver free to use
    // other inputs, including character mappings with a different case.
    assert_eq!(check(&[ground.ne(0)]), z3::SatResult::Unsat);
    assert_eq!(
        solver(&[], &ground.ne(0)).unwrap().check(),
        z3::SatResult::Sat
    );
}

#[test]
fn replay_keeps_every_required_premise_and_can_prove_a_stronger_claim() {
    let x = Int::new_const("arg_index");
    let decoy = Int::new_const("unrelated");
    let mut domain = vec![x.ge(0), x.le(8)];
    for bound in 0..14 {
        domain.push(decoy.ge(bound));
    }
    let forbidden = all(&[x.le(4), x.gt(4)]);
    for (size, violation, stronger, expected) in [
        (16, forbidden.clone(), true, z3::SatResult::Unsat),
        (15, forbidden, false, z3::SatResult::Unsat),
        (16, x.gt(8), false, z3::SatResult::Unsat),
        (16, x.ge(8), false, z3::SatResult::Sat),
    ] {
        let (checked, independent) = counterexample_check(&domain[..size], &violation).unwrap();
        assert_eq!(independent, stronger);
        let text = archive(&checked.get_assertions(), "beef", "read", independent).unwrap();
        assert!(text.starts_with("; read counterexample, wasm sha256 beef\n"));
        assert_eq!(text.contains("Stronger obligation"), stronger);
        assert_eq!(text.matches("(check-sat)").count(), 1);
        assert!(text.ends_with("(check-sat)\n"));
        assert_eq!(text.contains("unrelated"), !stronger);
        let replay = Solver::new();
        replay.load_smtlib2(text).unwrap();
        assert_eq!(replay.check(), expected);
        let original = solver(&domain[..size], &violation).unwrap();
        let equivalence = Solver::new();
        equivalence.assert(all(&original.get_assertions()).xor(all(&replay.get_assertions())));
        assert_eq!(equivalence.check(), z3::SatResult::Unsat);
    }
}

#[test]
fn a_unicode_probe_must_check_live_reads_and_fail_closed_at_its_limit() {
    let x = Int::new_const("codepoint");
    let mut reads = Lookups::default();
    let scalar = Value::atom(Ty::U32, x.clone());
    let flag = Bool::new_const("active");
    let observed = reads.observe(Unicode::Properties, 0, &[scalar], &flag);
    let wrong = observed.ne(Unicode::Properties.lookup(65, 0));
    let quiz = |point: u32, live: bool| {
        solver(
            &[],
            &all(&[
                x.eq(point),
                flag.eq(boolean(live)),
                observed.ge(0),
                observed.le(255),
                wrong.clone(),
            ]),
        )
        .unwrap()
    };
    assert!(reads.reachable(&quiz(65, false), "unused").unwrap());
    assert!(!reads.confirm(&quiz(65, true), "probe", None).unwrap());
    let reason = reads
        .confirm(&quiz(65, true), "limited", Some(0))
        .unwrap_err();
    assert!(reason.to_string().contains("inconclusive"));
    let invalid = reads
        .reachable(&quiz(0xd800, true), "surrogate")
        .unwrap_err();
    assert!(invalid.to_string().contains("inconclusive"));
    assert!(!reads.reachable(&quiz(65, true), "checked").unwrap());
}

#[test]
fn corrections_revisit_all_dependent_mappings_in_one_witness() {
    let mut reads = Lookups::default();
    let live = boolean(true);
    let x = Int::new_const("input_letter");
    let upper = reads.observe(
        Unicode::Upper,
        0,
        &[
            Value::atom(Ty::U32, x.clone()),
            Value::atom(Ty::U32, Int::from(0)),
        ],
        &live,
    );
    let nested = reads.observe(
        Unicode::Properties,
        0,
        &[Value::atom(Ty::U32, upper.clone())],
        &live,
    );
    let expected = Unicode::Properties.lookup(65, 0);
    let domain = [
        x.eq(97),
        upper.ge(0),
        upper.le(127),
        nested.ge(0),
        nested.le(255),
    ];
    // Even if an early abstract mapping points at a surrogate, we
    // can still refine the valid upstream entry first.
    let interim = solver(&[x.eq(97), upper.eq(0xd800)], &nested.eq(expected)).unwrap();
    assert_eq!(interim.check(), z3::SatResult::Sat);
    assert_eq!(
        reads.mismatches(&interim.get_model().unwrap()).unwrap(),
        BTreeSet::from([(Unicode::Upper, 0, 97)])
    );
    let yes = solver(&domain, &nested.eq(expected)).unwrap();
    assert!(reads.reachable(&yes, "a maps to A").unwrap());
    let m = yes.get_model().unwrap();
    assert_eq!(m.eval(&upper, true).unwrap().as_u64(), Some(65));
    let no = solver(&domain, &nested.ne(expected)).unwrap();
    assert!(!reads
        .reachable(&no, "A cannot change classification")
        .unwrap());
}
