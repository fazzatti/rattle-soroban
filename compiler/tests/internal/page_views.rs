use super::*;

fn read(ty: Ty) -> Helper {
    Helper::Buffer(Call {
        op: Op::Storage("rows".into(), "lookup".into()),
        args: vec![Ty::U32],
        ret: Ty::Option(Box::new(ty)),
    })
}

fn row() -> Ty {
    Ty::Named("Row".into())
}

fn schema(data: Data) -> Defs {
    let mut defs = Defs::default();
    defs.types.insert("Row".into(), data);
    defs
}

#[test]
fn metadata_uses_a_checked_map_and_allowance_keeps_its_private_fallback() {
    let mut p = crate::soroban::build(include_str!("../../../examples/sep41/token.rt")).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let mut spaces = linear::Space::plans(&p);
    linear::Space::prepare_writebacks(&p, &mut spaces);
    linear::Space::plan_records(&p, &mut spaces);
    let mut layout = Layout::default();
    for (m, space) in p.methods.iter().zip(&spaces) {
        layout.collect(&m.code, space);
    }
    assert_eq!(
        eligible(&layout, &p.defs),
        BTreeSet::from([Ty::Named("Metadata".into())])
    );
}

#[test]
fn a_shared_projection_rejects_mixed_producers_and_conflicting_consumers() {
    let defs = schema(Data::Struct(vec![("a".into(), Ty::I128)]));
    let pack = Call {
        op: Op::Pack(vec!["a".into()]),
        args: vec![Ty::I128],
        ret: row(),
    };
    let field = Call {
        op: Op::Field("a".into()),
        args: vec![row()],
        ret: Ty::I128,
    };
    let mut layout = Layout::default();
    layout.intern(Helper::Typed(pack.clone()));
    layout.intern(Helper::Buffer(field.clone()));
    assert!(eligible(&layout, &defs).is_empty());
    layout.intern(read(row()));
    assert_eq!(eligible(&layout, &defs), BTreeSet::from([row()]));
    for conflict in [
        pack.clone(),
        Call {
            op: Op::Field("unknown".into()),
            ..field.clone()
        },
        Call {
            ret: Ty::U128,
            ..field.clone()
        },
        Call {
            args: vec![Ty::Option(Box::new(row()))],
            ..field
        },
        Call {
            op: Op::Storage("other".into(), "get_or".into()),
            args: vec![Ty::U32],
            ret: Ty::Option(Box::new(row())),
        },
    ] {
        layout.helpers.push(Helper::Buffer(conflict));
        assert!(eligible(&layout, &defs).is_empty());
        layout.helpers.pop();
    }
    // A fallback discovered before the lookup also blocks the whole type.
    layout.helpers.insert(0, Helper::Buffer(pack));
    assert!(eligible(&layout, &defs).is_empty());
}

#[test]
fn only_flat_required_fields_in_canonical_short_symbol_order_qualify() {
    let mut layout = Layout::default();
    layout.intern(read(row()));
    layout.intern(read(Ty::U32));
    let four = vec![
        ("a".into(), Ty::Address),
        ("b".into(), Ty::Bool),
        ("c".into(), Ty::I64),
        ("d12345678".into(), Ty::String),
    ];
    let mut defs = schema(Data::Struct(four.clone()));
    assert_eq!(eligible(&layout, &defs), BTreeSet::from([row()]));
    defs.names.local_records.insert("Row".into());
    assert!(eligible(&layout, &defs).is_empty());
    let mut five = four;
    five.push(("e".into(), Ty::U32));
    for data in [
        Data::TupleStruct(vec![("0".into(), Ty::U32)]),
        Data::Struct(vec![]),
        Data::Struct(five),
        Data::Struct(vec![("b".into(), Ty::I32), ("a".into(), Ty::U32)]),
        Data::Struct(vec![("x".into(), Ty::U128), ("x".into(), Ty::U64)]),
        Data::Struct(vec![("d123456789".into(), Ty::U32)]),
        Data::Struct(vec![("a-b".into(), Ty::U32)]),
        Data::Struct(vec![(String::new(), Ty::U32)]),
    ] {
        assert!(eligible(&layout, &schema(data)).is_empty());
    }
    for payload in [
        Ty::Void,
        Ty::Val,
        Ty::Option(Box::new(Ty::U32)),
        Ty::Named("Nested".into()),
        Ty::Vec(Box::new(Ty::U32)),
    ] {
        let defs = schema(Data::Struct(vec![("field".into(), payload)]));
        assert!(eligible(&layout, &defs).is_empty());
    }
}

#[test]
fn empty_ranges_validate_all_keys_then_check_every_member_before_projecting() {
    let members = vec![
        ("decimals".into(), Ty::U32),
        ("name".into(), Ty::String),
        ("symbol".into(), Ty::String),
    ];
    let defs = schema(Data::Struct(members.clone()));
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 3);
    body.checked_map_view(2, &row());
    let ops = &body.code.ops;
    assert!(matches!(
        &ops[..6],
        [G(2), K(4), K(4), K(4), I::Call(0), I::Drop]
    ));
    assert_eq!(body.code.checks.len(), members.len());
    for (i, (key, ty)) in members.iter().enumerate() {
        let (pc, index) = body.code.checks[i];
        assert_eq!(pc, 9 + i * 5);
        assert!(matches!(
            &ops[pc - 3..=pc + 1],
            [G(2), K(k), I::Call(1), I::Call(c), I::Drop]
                if *k == Symbol::try_from_small_str(key).unwrap().to_val().get_payload() as i64
                    && *c == index
        ));
        assert!(matches!(
            &body.layout.helpers[index as usize],
            Helper::Typed(check) if check.op == Op::Check
                && check.args == std::slice::from_ref(ty) && &check.ret == ty
        ));
    }
    assert!(matches!(&ops[21..], [G(2)]));
    let mut reader = Body::new(&mut pool, &mut layout, &defs, 1);
    reader.map_view_field("name");
    let name = Symbol::try_from_small_str("name").unwrap();
    assert!(matches!(
        reader.code.ops.as_slice(),
        [G(0), K(k), I::Call(1)] if *k == name.to_val().get_payload() as i64
    ));
    assert_eq!(
        pool.hosts,
        ["sparse_map_unpack_to_linear_memory", "map_get"]
    );
    assert!(pool.data.is_empty());
}
