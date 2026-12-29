use super::*;

fn optional(ty: Ty) -> Ty {
    Ty::Option(Box::new(ty))
}

fn result(ok: Ty, err: Ty) -> Ty {
    Ty::Result(Box::new(ok), Box::new(err))
}

#[test]
fn private_and_shared_slots_check_the_same_words_in_the_same_order() {
    // The private pointer carries the field count in its high word.
    // In both layouts the SDK checker must see the amount before the date.
    let defs = Defs::default();
    let fields = [Ty::I128, Ty::U32];
    for dest in [Destination::Scratch(40), Destination::Private(2)] {
        let mut pool = Pool::default();
        let mut layout = Layout::default();
        let mut body = Body::new(&mut pool, &mut layout, &defs, 3);
        assert!(body.check_in_place(dest, fields.iter(), false));
        let loads: Vec<_> = body
            .code
            .ops
            .windows(2)
            .filter_map(|ops| match ops {
                [P(pos), I::I64Load(mem)] => Some(*pos as u64 + mem.offset),
                [I::I32WrapI64, I::I64Load(mem)] => Some(mem.offset),
                _ => None,
            })
            .collect();
        match dest {
            Destination::Scratch(_) => assert_eq!(loads, [40, 48]),
            Destination::Private(_) => {
                assert_eq!(loads, [0, 8]);
                assert_eq!(
                    body.code
                        .ops
                        .windows(2)
                        .filter(|ops| matches!(ops, [G(2), I::I32WrapI64]))
                        .count(),
                    2
                );
            }
        }
        assert_eq!(body.code.checks.len(), 2);
        assert!(matches!(
            layout.helpers.as_slice(),
            [
                Helper::Typed(Call {
                    op: Op::Check,
                    ret: Ty::I128,
                    ..
                }),
                Helper::Typed(Call {
                    op: Op::Check,
                    ret: Ty::U32,
                    ..
                })
            ]
        ));
        assert!(pool.hosts.is_empty());
    }

    // A nested decoder must get a copy before it reuses the scratch
    // space. A free Val before a constrained field needs no extra load.
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
    let scratch = Destination::Scratch(40);
    assert!(!body.check_in_place(scratch, [Ty::Tuple(vec![Ty::U32])].iter(), false));
    assert!(body.code.ops.is_empty());
    assert!(body.check_in_place(scratch, [Ty::Val, Ty::U32].iter(), false));
    assert!(matches!(
        body.code.ops.as_slice(),
        [I::Drop, P(48), I::I64Load(_), ..]
    ));
    assert_eq!(body.code.checks.len(), 1);
}

#[test]
fn free_wire_words_reuse_the_sparse_destination_without_loads_or_stores() {
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let defs = Defs::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
    body.decode_record(
        0,
        &vec![
            ("mark".into(), optional(Ty::Val)),
            ("reply".into(), result(Ty::Val, Ty::Error)),
        ],
    );
    assert!(matches!(body.code.ops.as_slice(), [
        G(0), K(keys), K(pos), K(count), I::Call(0), I::Drop,
        K(names), K(start), K(n), I::Call(1), S(0)
    ] if names == keys && start == pos && n == count && *n == u32val(2)));
    assert_eq!(
        pool.hosts,
        [
            "sparse_map_unpack_to_linear_memory",
            "map_new_from_linear_memory"
        ]
    );
    assert!(layout.helpers.is_empty());
}

#[test]
fn probes_validate_only_constrained_fields_in_order_without_writing_a_record() {
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut defs = Defs::default();
    defs.types.insert(
        "Denied".into(),
        Data::Enum(BTreeMap::from([("Limit".into(), 3)]), true),
    );
    let reply = result(Ty::Val, Ty::Named("Denied".into()));
    let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
    body.probe = true;
    body.decode_record(
        0,
        &vec![
            ("mark".into(), optional(Ty::Val)),
            ("reply".into(), reply.clone()),
            ("salt".into(), Ty::BytesN(32)),
        ],
    );
    let start = body.imports.scratch.start as i32;
    let offsets: Vec<_> = body
        .code
        .ops
        .windows(2)
        .filter_map(|pair| match pair {
            [P(at), I::I64Load(_)] => Some(*at),
            _ => None,
        })
        .collect();
    assert_eq!(offsets, [start + 8, start + 16]);
    assert_eq!(
        body.code
            .ops
            .iter()
            .filter(|op| matches!(op, I::Return))
            .count(),
        2
    );
    assert_eq!(pool.hosts, ["sparse_map_unpack_to_linear_memory"]);
    assert!(matches!(layout.helpers.as_slice(), [
        Helper::Typed(Call { op: Op::Accepts(t), .. }),
        Helper::Typed(Call { op: Op::Accepts(Ty::BytesN(32)), .. }),
    ] if *t == reply));
}

#[test]
fn nested_decoders_save_every_word_before_the_first_member_call() {
    let mut defs = Defs::default();
    defs.types
        .insert("Child".into(), Data::Struct(vec![("id".into(), Ty::U32)]));
    for child in [
        optional(Ty::Named("Child".into())),
        result(Ty::Tuple(vec![Ty::Bool, Ty::Val]), Ty::Error),
        Ty::Curve(Wrapper::Bls12381Fr),
    ] {
        let mut pool = Pool::default();
        let mut layout = Layout::default();
        let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
        body.decode_record(0, &vec![("child".into(), child), ("tail".into(), Ty::Val)]);
        let first = body.code.checks[0].0;
        assert_eq!(
            body.code.ops[..first]
                .iter()
                .filter(|op| matches!(op, I::I64Load(_)))
                .count(),
            2
        );
        assert_eq!(
            body.code.ops[first..]
                .iter()
                .filter(|op| matches!(op, I::I64Store(_)))
                .count(),
            2
        );
    }
}

#[test]
fn tuple_rebuilding_still_passes_each_word_once_including_unchecked_values() {
    let defs = Defs::default();
    for (first, save) in [
        (optional(Ty::Val), false),
        (Ty::Tuple(vec![Ty::Bool]), true),
    ] {
        let mut pool = Pool::default();
        let mut layout = Layout::default();
        let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
        body.decode_tuple(0, [first, Ty::U32].iter());
        assert_eq!(
            body.code
                .ops
                .iter()
                .filter(|op| matches!(op, I::I64Load(_)))
                .count(),
            2
        );
        assert_eq!(body.next > 1, save);
        assert!(matches!(layout.helpers.last(), Some(Helper::Vector(2))));
    }
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
    body.decode_tuple(0, [Ty::Val, Ty::Bool].iter());
    assert!(matches!(
        layout.helpers.as_slice(),
        [Helper::Typed(Call {
            op: Op::Check,
            ret: Ty::Bool,
            ..
        })]
    ));
}

#[test]
fn captured_authorization_arguments_still_reach_their_dedicated_slot() {
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let defs = Defs::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
    let slot = body.temp();
    body.capture = Some(slot);
    body.decode_record(0, &vec![("args".into(), Ty::Vec(Box::new(Ty::Val)))]);
    assert!(body
        .code
        .ops
        .iter()
        .any(|op| matches!(op, I::LocalTee(i) if *i == slot)));
    assert_eq!(pool.hosts, ["sparse_map_unpack_to_linear_memory"]);
}

#[test]
fn groups_preserve_alignment_and_never_conflate_different_payload_checks() {
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let defs = Defs::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 3);
    // Four unit tags, then two pairs of identical payloads. The final,
    // incomplete pair cannot consume the undeclared next index.
    let cases = BTreeMap::from([
        ("A".into(), vec![]),
        ("B".into(), vec![]),
        ("C".into(), vec![]),
        ("D".into(), vec![]),
        ("E".into(), vec![Ty::U32]),
        ("F".into(), vec![Ty::U32]),
        ("G".into(), vec![Ty::Bool]),
        ("H".into(), vec![Ty::Bool]),
        ("I".into(), vec![Ty::Bool]),
    ]);
    body.union_payload(0, 1, 2, &cases, None);
    let masks: Vec<_> = body
        .code
        .ops
        .windows(2)
        .filter_map(|ops| match ops {
            [K(mask), I::I64And] => Some(*mask),
            _ => None,
        })
        .collect();
    assert_eq!(masks, [!(3i64 << 32), !(1i64 << 32), !(1i64 << 32)]);
    assert_eq!(body.code.checks.len(), 3);
    assert_eq!(
        body.code
            .ops
            .iter()
            .filter(|op| matches!(op, I::Br(1)))
            .count(),
        4
    );
    assert!(matches!(
        body.code.ops.as_slice(),
        [.., I::Unreachable, I::End]
    ));
    assert!(matches!(
        layout.helpers.as_slice(),
        [
            Helper::Typed(Call {
                op: Op::Check,
                ret: Ty::U32,
                ..
            }),
            Helper::Typed(Call {
                op: Op::Check,
                ret: Ty::Bool,
                ..
            }),
        ]
    ));
}

#[test]
fn a_late_missing_member_cannot_prevent_an_earlier_probe() {
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let defs = Defs::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 3);
    body.probe = true;
    let pair = vec![Ty::U32, Ty::Bool];
    let cases = BTreeMap::from([
        ("A".into(), vec![]),
        ("B".into(), pair.clone()),
        ("C".into(), pair),
    ]);
    body.union_payload(0, 1, 2, &cases, None);
    // Identical layouts at indices 1 and 2 do not form an aligned block.
    assert_eq!(body.code.checks.len(), 4);
    for pair in body.code.checks.chunks_exact(2) {
        let between = &body.code.ops[pair[0].0..pair[1].0];
        assert!(between.iter().any(|op| matches!(op, I::I64LeU)));
        assert_eq!(
            between.iter().filter(|op| matches!(op, I::Return)).count(),
            2
        );
    }
}
