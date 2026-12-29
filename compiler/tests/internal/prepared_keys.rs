use super::*;

fn token() -> Program {
    let mut p = crate::soroban::build(include_str!("../../../examples/sep41/token.rt")).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn plan(p: &Program) -> Vec<Space> {
    let mut spaces = Space::plans(p);
    Space::prepare_writebacks(p, &mut spaces);
    Space::plan_records(p, &mut spaces);
    spaces
}

#[test]
fn only_matching_repeated_ledger_keys_keep_the_encoded_vector() {
    let mut p = token();
    let spaces = plan(&p);
    let mut found = BTreeSet::new();
    for (m, space) in p.methods.iter().zip(&spaces) {
        for c in &space.prepared {
            match &c.op {
                Op::Variant(_) => assert!(matches!(space.helper(c), Helper::Typed(_))),
                Op::Storage(_, op) => {
                    assert!(matches!(space.helper(c), Helper::Keyed(_)));
                    assert!(!space.reserves(c));
                    found.insert((m.name.clone(), op.clone()));
                }
                _ => unreachable!(),
            }
        }
    }
    assert_eq!(
        found,
        BTreeSet::from([
            ("read_balance".into(), "lookup".into()),
            ("read_balance".into(), "extend_ttl".into()),
            ("set_allowance".into(), "set".into()),
            ("set_allowance".into(), "extend_ttl".into())
        ])
    );
    let original: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    assert!(p
        .methods
        .iter()
        .zip(original)
        .all(|(m, code)| m.code == code));
}

#[test]
fn projections_stay_local_and_a_raw_key_requires_the_general_adapter() {
    let mut p = token();
    let i = p
        .methods
        .iter()
        .position(|m| m.name == "read_balance")
        .unwrap();
    let spaces = plan(&p);
    let initial = &spaces[i];
    let pack = initial
        .prepared
        .iter()
        .find(|c| matches!(c.op, Op::Variant(_)))
        .unwrap();
    let lookup = initial
        .prepared
        .iter()
        .find(|c| matches!(&c.op,Op::Storage(_,name) if name=="lookup"))
        .unwrap();
    let field = initial
        .records
        .iter()
        .find(|c| matches!(&c.op,Op::Field(k) if k=="1"))
        .unwrap();
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body::new(&mut pool, &mut layout, &p.defs, 1);
    assert!(body.prepared_key(field).is_err());

    // The same typed storage operation is also called directly, without
    // a projection. A per-callsite analysis would miss this interference.
    let original = p.methods[i].code.clone();
    p.methods[i]
        .code
        .extend([Step::Get(0), Step::Call(lookup.clone()), Step::Drop]);
    assert!(plan(&p)[i].prepared.is_empty());
    p.methods[i].code = original;
    let mut calls = Vec::new();
    let block = [Step::Block(vec![Step::Call(pack.clone())])];
    sites(&block, &mut calls);
    assert_eq!(calls.len(), 1);

    // A field passed to a different operation, or captured by a local,
    // must stay an ordinary payload even when other access sites match.
    for tail in [vec![Step::Call(pack.clone())], vec![Step::Set(0)], vec![]] {
        let mut space = Space {
            records: initial.records.clone(),
            ..Space::default()
        };
        p.methods[i].code = vec![Step::Call(pack.clone()), Step::Call(field.clone())];
        p.methods[i].code.extend(tail);
        space.reuse_keys(&p.defs, &p.methods[i]);
        assert!(space.prepared.is_empty());
    }
}
