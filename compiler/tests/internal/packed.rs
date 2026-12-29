use super::*;
use crate::OptimizationGoal;
use wasmi::{Engine, Linker, Module, Store};
use wasmparser::{Operator, Parser, Payload};

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl};

enum Pick { Empty, Set(u32) }
fn chosen(p: Pick, fallback: u32) -> u32 {
    match p { Pick::Set(n) => n, Pick::Empty => fallback }
}

struct State { amount: i32, live: bool }
fn read(s: State) -> i32 { if s.live { s.amount } else { s.amount.wrapping_sub(1) } }
fn part(t: (i32, bool), other: i32) -> i32 { if t.1 { t.0 } else { other } }

#[contract] pub struct Selection;
#[contractimpl] impl Selection {
    pub fn pick(a: u32, b: u32, enabled: bool) -> u32 {
        let p = if enabled { Pick::Set(a) } else { Pick::Empty };
        chosen(p, b)
    }
    pub fn score(a: u32, b: u32, enabled: bool) -> u32 {
        let value: Result<u32,u32> = if enabled { Ok(a) } else { Err(b) };
        match value { Ok(n) => n, Err(n) => n.wrapping_add(1) }
    }
    pub fn amount(a: i32, b: i32, enabled: bool) -> i32 {
        let s = if enabled {
            State { amount: a, live: true }
        } else {
            State { live: false, amount: b }
        };
        read(s)
    }
    pub fn component(a: i32, b: i32, enabled: bool) -> i32 {
        part((a, enabled), b)
    }
}"#;

fn select(p: &Program) -> Vec<Space> {
    let mut spaces = Space::plans(p);
    Space::prepare_writebacks(p, &mut spaces);
    Space::plan_records(p, &mut spaces);
    Space::plan_packed(p, &mut spaces);
    spaces
}

#[test]
fn two_lanes_survive_private_calls_and_both_tag_extremes_without_imports() {
    let mut p = crate::soroban::build(SOURCE).unwrap();
    let source: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let (wasm, layout) = encode(&p).unwrap();
        assert_eq!(layout.imports, 0);
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut store = Store::new(&engine, ());
        let vm = Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let call = |name: &str| {
            vm.get_typed_func::<(i64, i64, i64), i64>(&store, name)
                .unwrap()
        };
        let (pick, score, amount, part) = (
            call("pick"),
            call("score"),
            call("amount"),
            call("component"),
        );
        for (a, b) in [
            (0u32, 0u32),
            (u32::MAX, 0),
            (2, u32::MAX),
            (1 << 31, 0x7fff_ffff),
        ] {
            for flag in [false, true] {
                let selected = if flag { a } else { b };
                let tag = |n: u32, t: i64| ((n as i64) << 32) | t;
                let unsigned = (tag(a, 4), tag(b, 4), flag as i64);
                let signed = (tag(a, 5), tag(b, 5), flag as i64);
                assert_eq!(pick.call(&mut store, unsigned).unwrap(), tag(selected, 4));
                assert_eq!(
                    score.call(&mut store, unsigned).unwrap(),
                    tag(if flag { a } else { b.wrapping_add(1) }, 4)
                );
                assert_eq!(
                    amount.call(&mut store, signed).unwrap(),
                    tag(if flag { a } else { b.wrapping_sub(1) }, 5)
                );
                assert_eq!(part.call(&mut store, signed).unwrap(), tag(selected, 5));
            }
        }
        // The unused scalar and the Boolean must be checked before any branch.
        for bad in [(5, 4, 0), (4, 0x104, 1), (4, 4, 2), (4, 4, -1)] {
            assert!(pick.call(&mut store, bad).is_err());
        }
        assert!(part.call(&mut store, (4, 5, 0)).is_err());
        let offset = Parser::new(0)
            .parse_all(&wasm)
            .find_map(|item| {
                let Payload::CodeSectionEntry(body) = item.unwrap() else {
                    return None;
                };
                body.get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                    .find_map(|item| {
                        let (op, at) = item.unwrap();
                        matches!(op, Operator::I64And).then_some(at)
                    })
            })
            .unwrap();
        let mut changed = wasm.clone();
        changed[offset] = 0x85; // i64.xor, same arity and result type as the lane mask
        assert!(lift::decode(&mut p, &changed).is_err());
        lift::decode(&mut p, &wasm).unwrap();
        for (m, code) in p.methods.iter().zip(&source) {
            assert_eq!(&m.code, code);
        }
    }
}

#[test]
fn private_newtypes_retain_the_checked_word_beside_wire_receipts() {
    let p = crate::soroban::build(include_str!("../parity/receivers/contract.rt")).unwrap();
    let spaces = select(&p);
    let at = |name: &str| p.methods.iter().position(|m| m.name == name).unwrap();
    let selected = &spaces[at("spend")].packed;
    for name in ["Limit", "Budget"] {
        let ty = Ty::LocalRecord(name.into());
        assert!(selected.iter().any(|c| c.ret == ty), "{name}: {selected:?}");
        assert!(selected.iter().any(|c| c.args.contains(&ty)));
    }
    assert!(!selected
        .iter()
        .any(|c| matches!(c.ret, Ty::Named(_) | Ty::Tuple(_))));
    assert!(spaces[at("grant")].packed.is_empty());
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl};
struct Signed(i32);
struct Label { live: bool }
fn accept(s: Signed, l: Label) -> i32 { if l.live { s.0 } else { 0 } }
#[contract] pub struct Keep;
#[contractimpl] impl Keep {
    pub fn choose(n: i32, live: bool) -> i32 {
        accept(Signed(n), Label { live })
    }
}"#,
    )
    .unwrap();
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, 0);
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut store = Store::new(&engine, ());
    let vm = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let choose = vm
        .get_typed_func::<(i64, i64), i64>(&store, "choose")
        .unwrap();
    for n in [i32::MIN, -1, 0, i32::MAX] {
        let value = (i64::from(n) << 32) | 5;
        assert_eq!(choose.call(&mut store, (value, 1)).unwrap(), value);
        assert_eq!(choose.call(&mut store, (value, 0)).unwrap(), 5);
        assert!(choose.call(&mut store, (value ^ 1, 0)).is_err());
        assert!(choose.call(&mut store, (value, 2)).is_err());
    }
    lift::decode(&mut p, &wasm).unwrap();
    let label = Ty::LocalRecord("Label".into());
    let word = Word::of(&p.defs, &label).unwrap();
    assert!(!word.accepts(
        &label,
        &Call {
            op: Op::Pack(vec!["other".into()]),
            args: vec![Ty::Bool],
            ret: label.clone(),
        }
    ));
    assert!(!word.accepts(
        &label,
        &Call {
            op: Op::Convert,
            args: vec![label.clone()],
            ret: Ty::Bool,
        }
    ));
    p.defs.tagged_records.insert("Label".into());
    assert!(Word::of(&p.defs, &label).is_none());
    assert!(!wire_record(&p.defs, &Ty::Named("Missing".into())));
}

#[test]
fn public_vectors_and_nested_heap_elements_stay_on_the_sdk_path() {
    let p = crate::soroban::build(include_str!("../parity/parcels/contract.rt")).unwrap();
    let spaces = select(&p);
    let at = |name: &str| p.methods.iter().position(|m| m.name == name).unwrap();
    let selected = &spaces[at("select")].packed;
    assert!(selected.iter().any(|c| matches!(c.ret, Ty::GenericEnum(_))));
    assert!(selected.iter().any(|c| matches!(c.op, Op::Field(_))));
    assert!(!selected.iter().any(|c| matches!(c.ret, Ty::Tuple(_))));
    assert!(spaces[at("last")].packed.is_empty());

    let p = crate::soroban::build(include_str!("../parity/outcomes/contract.rt")).unwrap();
    let spaces = select(&p);
    let at = |name: &str| p.methods.iter().position(|m| m.name == name).unwrap();
    assert!(spaces[at("reconcile")]
        .packed
        .iter()
        .any(|c| matches!(c.ret, Ty::LocalResult(..))));
    assert!(spaces[at("nested")].packed.is_empty());
}

#[test]
fn observers_unknown_producers_and_conflicting_plans_pin_the_component() {
    let mut p = crate::soroban::build(SOURCE).unwrap();
    let owner = Ty::LocalEnum("Pick".into());
    let producer = p.methods.iter().position(|m| m.name == "pick").unwrap();
    let consumer = p
        .methods
        .iter()
        .position(|m| {
            p.defs.functions[&m.name]
                .args
                .iter()
                .any(|(_, t)| t == &owner)
        })
        .unwrap();
    for prior in 0..3 {
        let mut spaces = Space::plans(&p);
        let space = &mut spaces[consumer];
        match prior {
            0 => space.observes_handles = true,
            1 => space.enabled = true,
            _ => {
                space.records.insert(Call {
                    op: Op::Field("0".into()),
                    args: vec![owner.clone()],
                    ret: Ty::U32,
                });
            }
        }
        Space::plan_packed(&p, &mut spaces);
        assert!(spaces[producer].packed.is_empty());
    }
    let before = p.methods[consumer].code.clone();
    for extra in [
        Call {
            op: Op::Convert,
            args: vec![Ty::U32],
            ret: owner.clone(),
        },
        Call {
            op: Op::Check,
            args: vec![owner.clone()],
            ret: owner.clone(),
        },
        Call {
            op: Op::Field("1".into()),
            args: vec![owner.clone()],
            ret: Ty::I32,
        },
        Call {
            op: Op::Field("2".into()),
            args: vec![owner.clone()],
            ret: Ty::U32,
        },
        Call {
            op: Op::Pack(vec![]),
            args: vec![Ty::Bool],
            ret: owner.clone(),
        },
        Call {
            op: Op::Pack(vec![]),
            args: vec![owner.clone()],
            ret: Ty::Vec(Box::new(owner.clone())),
        },
    ] {
        p.methods[consumer]
            .code
            .push(Step::Block(vec![Step::Call(extra)]));
        let mut spaces: Vec<_> = p.methods.iter().map(|_| Space::default()).collect();
        Space::plan_packed(&p, &mut spaces);
        assert!(spaces[producer].packed.is_empty());
        p.methods[consumer].code.clone_from(&before);
    }
    let id = &p.methods[consumer].name;
    // Even an unused public argument pins the owner's representation.
    p.defs.functions.get_mut(id).unwrap().public = true;
    let mut spaces: Vec<_> = p.methods.iter().map(|_| Space::default()).collect();
    Space::plan_packed(&p, &mut spaces);
    assert!(spaces[producer].packed.is_empty());
    // A private return that could confuse the word with Void does too.
    let sig = p.defs.functions.get_mut(id).unwrap();
    sig.public = false;
    sig.ret = Ty::Option(Box::new(owner));
    Space::plan_packed(&p, &mut spaces);
    assert!(spaces[producer].packed.is_empty());
}

#[test]
fn only_projected_pairs_are_packed_in_a_mixed_component() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl};
#[contract] pub struct Select;
#[contractimpl] impl Select {
    pub fn first(a: u32, b: u32, live: bool) -> u32 { b }
}"#,
    )
    .unwrap();
    // Construct IR directly so the front end cannot fold away the dropped
    // tuple or forward the field read before we exercise the planner.
    let pair = |second: Ty| Call {
        op: Op::Pack(vec![]),
        args: vec![Ty::U32, second.clone()],
        ret: Ty::Tuple(vec![Ty::U32, second]),
    };
    let unread = pair(Ty::Bool);
    let read = pair(Ty::U32);
    let field = Call {
        op: Op::Field("0".into()),
        args: vec![read.ret.clone()],
        ret: Ty::U32,
    };
    p.methods[0].code = vec![
        Step::Get(0),
        Step::Get(2),
        Step::Call(unread.clone()),
        Step::Drop,
        Step::Get(1),
        Step::Get(0),
        Step::Call(read.clone()),
        Step::Call(field.clone()),
        Step::Return,
    ];
    let mut spaces = [Space::default()];
    Space::plan_packed(&p, &mut spaces);
    assert!(!spaces[0].packed.contains(&unread));
    assert_eq!(spaces[0].packed, BTreeSet::from([read, field]));
}

#[test]
fn missing_layouts_and_unplanned_consumers_have_no_word_encoding() {
    let defs = Defs::default();
    let unknown = Ty::LocalRecord("Unresolved".into());
    assert!(Word::of(&defs, &unknown).is_none());
    assert!(Pair::of(&defs, &unknown).is_none());
    assert!(Pair::of(&defs, &Ty::LocalEnum("Missing".into())).is_none());
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
    let call = Call {
        op: Op::Convert,
        args: vec![Ty::Tuple(vec![Ty::U32, Ty::U32])],
        ret: Ty::Val,
    };
    assert!(body.packed(&call).unwrap_err().contains("field projection"));
    assert!(body.code.ops.is_empty());
}

#[test]
fn constructors_require_an_exact_scalar_layout_and_all_named_keys() {
    let mut defs = Defs::default();
    let owner = Ty::LocalRecord("Report".into());
    defs.types.insert(
        "Report".into(),
        Data::Struct(vec![("a".into(), Ty::I32), ("b".into(), Ty::Bool)]),
    );
    let pair = Pair::of(&defs, &owner).unwrap();
    assert!(pair.order(&["a".into(), "a".into()]).is_none());
    assert!(pair.order(&[]).is_none());
    assert_eq!(pair.order(&["b".into(), "a".into()]), Some([1, 0]));
    defs.tagged_records.insert("Report".into());
    assert!(Pair::of(&defs, &owner).is_none());
    defs.tagged_records.clear();
    defs.types.insert(
        "Report".into(),
        Data::TupleStruct(vec![("0".into(), Ty::U32)]),
    );
    assert!(Pair::of(&defs, &owner).is_none());
    assert!(Pair::of(&defs, &Ty::Tuple(vec![Ty::I64, Ty::I32])).is_none());
    assert!(Pair::of(&defs, &Ty::Tuple(vec![Ty::I32])).is_none());
    assert!(Pair::of(
        &defs,
        &Ty::LocalResult(Box::new(Ty::Bool), Box::new(Ty::U32))
    )
    .is_none());
    let mut p = crate::soroban::build(
        &SOURCE
            .replace("Empty, Set(u32)", "Empty, Set(u32), Other(bool)")
            .replace(
                "Pick::Empty => fallback",
                "Pick::Empty => fallback, Pick::Other(_) => fallback",
            ),
    )
    .unwrap();
    assert!(Pair::of(&p.defs, &Ty::LocalEnum("Pick".into())).is_none());
    p.defs
        .local_enums
        .get_mut("Pick")
        .unwrap()
        .cases
        .get_mut("Set")
        .unwrap()
        .fields
        .clear();
    assert!(Pair::of(&p.defs, &Ty::LocalEnum("Pick".into())).is_none());
}
