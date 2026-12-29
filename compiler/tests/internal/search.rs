use super::*;
use crate::OptimizationGoal;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::Vec;
#[contract] pub fn run(v: Vec<u32>, needle: u32) -> u32 reads {} {
    match v.binary_search(needle) {
        Ok(i) => i,
        Err(i) => i.wrapping_add(1),
    }
}"#;

fn sample() -> Program {
    let mut p = crate::soroban::build(SOURCE).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

#[test]
fn the_exact_sdk_sequence_needs_both_readers_and_the_original_interpretation() {
    let p = sample();
    let mut method = p.methods[0].clone();
    let start = method
        .code
        .iter()
        .position(|s| matches!(s,Step::Call(Call{op:Op::Host(id),..}) if id=="vec_binary_search"))
        .unwrap();
    let scope = Reads::search_slots(&method, 2).unwrap();
    let mut space = linear::Space::default();
    space.search_slots = scope;
    let steps = &method.code[start..start + WIDTH];
    let search = detect(steps, &space).unwrap();
    let mut replay = vec![];
    let last = search.restore(&mut replay, false, false).unwrap();
    replay.push(Step::Call(last.clone()));
    assert_eq!(&replay, steps);
    for (address, predicate) in [(true, false), (false, true)] {
        assert!(search.restore(&mut vec![], address, predicate).is_err());
    }
    for len in 0..WIDTH {
        assert!(detect(&steps[..len], &space).is_none());
    }
    let slot = search.slot;
    for (i, op) in [
        (0, Op::ExplicitHost("vec_binary_search".into())),
        (3, Op::Literal("31".into())),
        (4, Op::Arithmetic("wrapping_shr".into())),
        (5, Op::Literal("0".into())),
        (6, Op::Arithmetic("!=".into())),
        (8, Op::Convert),
        (9, Op::Pack(vec!["tag".into(), "i".into()])),
    ] {
        let mut damaged = steps.to_vec();
        let Step::Call(c) = &mut damaged[i] else {
            unreachable!()
        };
        c.op = op;
        assert!(detect(&damaged, &space).is_none());
    }
    let mut damaged = steps.to_vec();
    damaged[7] = Step::Get(1);
    assert!(detect(&damaged, &space).is_none());
    damaged[7] = Step::Get(slot);
    damaged[9] = Step::Drop;
    assert!(detect(&damaged, &space).is_none());
    space.observes_handles = true;
    assert!(detect(steps, &space).is_none());
    method
        .code
        .push(Step::Block(vec![Step::Get(slot), Step::Drop]));
    assert!(!Reads::search_slots(&method, 2).unwrap().contains(&slot));
}

#[test]
fn search_preserves_both_lanes_and_replays_across_profiles() {
    use wasmi::{Caller, Engine, Linker, Module, Store};
    let mut p = sample();
    let original = p.methods[0].code.clone();
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let (bytes, layout) = encode(&p).unwrap();
        assert!(
            layout
                .helpers
                .iter()
                .any(|h| matches!(h,Helper::Search(s) if s.packed)),
            "{original:?}"
        );
        assert_eq!(layout.imports, 1);
        lift::decode(&mut p, &bytes).unwrap();
        assert_eq!(p.methods[0].code, original);
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut linker = Linker::new(&engine);
        let mut store = Store::new(&engine, (0i64, 0usize));
        linker
            .func_wrap(
                "v",
                "f",
                |mut c: Caller<'_, (i64, usize)>, v: i64, key: i64| {
                    assert_eq!(v, 75);
                    assert_eq!(key, 7_i64 << 32 | 4);
                    c.data_mut().1 += 1;
                    c.data().0
                },
            )
            .unwrap();
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = vm.get_typed_func::<(i64, i64), i64>(&store, "run").unwrap();
        let mut calls = 0;
        for found in [false, true] {
            for index in [0u32, 1, 1 << 31, u32::MAX] {
                store.data_mut().0 = i64::from(index) | ((found as i64) << 32);
                let got = run.call(&mut store, (75, 7_i64 << 32 | 4)).unwrap();
                let expected = if found { index } else { index.wrapping_add(1) };
                assert_eq!(got, i64::from(expected) << 32 | 4);
                calls += 1;
                assert_eq!(store.data().1, calls);
            }
        }
        assert!(run.call(&mut store, (76, 4)).is_err());
        assert!(run.call(&mut store, (75, 5)).is_err());
        assert_eq!(store.data().1, calls);
    }
}

#[test]
fn a_host_result_with_an_unpacked_consumer_keeps_the_typed_pair() {
    let mut p = crate::soroban::build(
        &SOURCE
            .replace("Vec<u32>", "Vec<u64>")
            .replace("needle: u32", "needle: u64"),
    )
    .unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let original = p.methods[0].code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    assert!(layout
        .helpers
        .iter()
        .any(|h| matches!(h,Helper::Search(s) if !s.packed)));
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original);
}
