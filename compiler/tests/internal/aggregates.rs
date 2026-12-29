use super::*;
use Step::{Get, Set};

fn pair() -> Expanded {
    let ty = Ty::Tuple(vec![Ty::U32, Ty::Bool]);
    let code = vec![
        Get(0),
        Get(1),
        Step::Call(Call {
            op: Op::Pack(vec![]),
            args: vec![Ty::U32, Ty::Bool],
            ret: ty.clone(),
        }),
        Set(2),
        Get(2),
        Set(3),
        Get(3),
        Step::Call(Call {
            op: Op::Field("1".into()),
            args: vec![ty.clone()],
            ret: Ty::Bool,
        }),
    ];
    Expanded {
        locals: vec![Ty::U32, Ty::Bool, ty.clone(), ty],
        code,
        inlined: BTreeSet::new(),
    }
}

#[test]
fn projection_reuses_the_snapshot_not_the_latest_parent() {
    let defs = Defs::default();
    let mut plan = pair();
    let pack = plan.code[2].clone();
    plan.code
        .splice(6..6, [Get(2), Step::Drop, Get(0), Get(1), pack, Set(2)]);
    replace(&defs, &mut plan).unwrap();
    assert_eq!(plan.code.last(), Some(&Get(5)));
    assert_eq!(plan.locals.len(), 8);
    let mut updated = pair();
    updated.code.splice(6..6, [Set(3)]);
    replace(&defs, &mut updated).unwrap();
    assert!(matches!(
        updated.code.last(),
        Some(Step::Call(Call {
            op: Op::Field(_),
            ..
        }))
    ));
    let mut values = pair();
    values.code[1] = Expr::literal(Ty::Bool, 1).code.pop().unwrap();
    replace(&defs, &mut values).unwrap();
    assert_eq!(&values.code[2..4], &[Set(5), Set(4)]);
}

#[test]
fn mismatches_and_escapes_reject_the_entire_candidate() {
    for change in 0..8 {
        let mut plan = pair();
        match change {
            0 => plan.locals[2] = Ty::U64,
            1 => plan.locals[3] = Ty::U64,
            2 => plan.code[7] = Step::Return,
            3 => {
                plan.code.pop();
            }
            _ => {
                let Step::Call(c) = &mut plan.code[7] else {
                    unreachable!()
                };
                match change {
                    4 => c.op = Op::Field("missing".into()),
                    5 => c.op = Op::Field("2".into()),
                    6 => c.ret = Ty::U64,
                    _ => c.args.clear(),
                }
            }
        }
        assert!(replace(&Defs::default(), &mut plan).is_none());
    }
    let pair = Snapshot {
        base: 5,
        names: vec!["next".into(), "prior".into()],
        width: 2,
    };
    assert_eq!(pair.field("prior"), Some(6));
    assert_eq!(pair.field("next"), Some(5));
    assert_eq!(pair.field("0"), None);
}

fn sample() -> Program {
    crate::soroban::build(r#"#![dialect(Rust)]
#![soroban]
struct Entry<T>{ prior:T, current:T }
impl<T:Copy> Entry<T>{
    fn create(x:T,y:T)->Self { Self {current:y,prior:x} }
    fn first(&self)->T { self.prior }
}
#[contract] pub struct Board;
#[contractimpl] impl Board {
    pub fn read(x:u32,y:u32)->u32 requires {true} ensures { result==x } { let e=Entry::create(x,y); e.first() }
}"#).unwrap()
}

#[test]
fn only_private_leaves_without_observable_handles_or_specification_edges_are_retired() {
    let mut p = sample();
    let spec = crate::soroban::abi::encode(&p);
    assert!(p.methods.len() > 1);
    simplify(&mut p);
    assert_eq!(p.methods.len(), 1);
    assert_eq!(p.methods[0].name, "read");
    assert!(!p.methods[0].code.iter().any(|s| matches!(
        s,
        Step::Invoke(_)
            | Step::Call(Call {
                op: Op::Pack(_) | Op::Field(_),
                ..
            })
    )));
    assert_eq!(crate::soroban::abi::encode(&p), spec);

    let mut p = sample();
    let m = p.methods.iter_mut().find(|m| m.name == "read").unwrap();
    m.code.push(Step::Call(Call {
        op: Op::Wire(Wire::Payload),
        args: vec![Ty::Val],
        ret: Ty::U64,
    }));
    let before = m.code.clone();
    simplify(&mut p);
    let m = p.methods.iter().find(|m| m.name == "read").unwrap();
    assert_eq!(m.code, before);

    let mut p = sample();
    let mut refs = ["fold".to_owned(), "view".to_owned(), "unused".to_owned()]
        .into_iter()
        .collect();
    let m = p.methods.iter_mut().find(|m| m.name == "read").unwrap();
    m.sum_source = Some(vec![Step::Invoke("fold".into())]);
    m.rules[0].condition.push(Step::Invoke("view".into()));
    proof::keep_referenced(&p, &mut refs);
    assert_eq!(refs, BTreeSet::from(["unused".to_owned()]));
}

#[test]
fn an_unused_field_computation_is_still_evaluated() {
    let mut plan = pair();
    let risk = Step::Call(Call {
        op: Op::Arithmetic("/".into()),
        args: vec![Ty::U32; 2],
        ret: Ty::U32,
    });
    plan.code.splice(1..1, [Get(0), risk.clone()]);
    replace(&Defs::default(), &mut plan).unwrap();
    assert!(plan.code.contains(&risk));
}

#[test]
fn only_the_component_with_an_explicit_guest_memory_address_keeps_its_record() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,Bytes,Env};
        struct Pair { a:u32, b:u32 }
        // The two calls keep the record alive through the earlier
        // scalar pass. Sharing a helper would connect both components.
        fn raw_first(pair:Pair)->u32 {pair.a}
        fn typed_first(pair:Pair)->u32 {pair.a}
        fn inspect(at:u32)->Bytes { host::bytes_new_from_linear_memory(at,8) }
        #[contract] pub struct Board;
        #[contractimpl] impl Board {
            pub fn raw(x:u32,y:u32,at:u32)->(u32,Bytes) {
                let pair=Pair{a:x,b:y};
                (raw_first(pair),inspect(at))
            }
            pub fn typed(e:Env,x:u32,y:u32)->(u32,Bytes) {
                let pair=Pair{a:x,b:y};
                (typed_first(pair),Bytes::from_slice(&e,b"x"))
            }
        }"#,
    )
    .unwrap();
    let index = |name: &str| p.methods.iter().position(|m| m.name == name).unwrap();
    let (raw, typed) = (index("raw"), index("typed"));
    let (edges, observed) = p.handle_graph();
    assert!(observed[raw]);
    let explicit = |step: &Step| {
        matches!(step, Step::Call(Call { op: Op::Host(id), .. })
            if id == "bytes_new_from_linear_memory")
    };
    assert!(edges[raw]
        .iter()
        .any(|&i| observed[i] && p.methods[i].code.iter().any(explicit)));
    assert!(!observed[typed]);
    let packs_pair = |defs: &Defs, m: &Method| {
        m.code
            .iter()
            .any(|s| matches!(s, Step::Call(Call { op: Op::Pack(_),ret, .. }) if record(defs,ret)))
    };
    assert!(packs_pair(&p.defs, &p.methods[raw]));
    assert!(packs_pair(&p.defs, &p.methods[typed]));
    let before = p.methods[raw].code.clone();
    simplify(&mut p);
    let export = |name: &str| p.methods.iter().find(|m| m.name == name).unwrap();
    assert_eq!(export("raw").code, before);
    assert!(!packs_pair(&p.defs, export("typed")));
}
