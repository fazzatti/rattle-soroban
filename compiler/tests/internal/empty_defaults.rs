use super::*;
use crate::OptimizationGoal;
use adapters::u32val;
use wasmi::{Caller, Engine, Linker, Module, Store, TrapCode};

const SOURCE: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, vec, Env, Vec};
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn read(e: Env, k: u32) -> Vec<u32> {
        e.storage().persistent().get::<_, Vec<u32>>(&k).unwrap_or(vec![&e])
    }
    pub fn empty(e: Env) -> Vec<u32> { vec![&e] }
}";

fn program(text: &str) -> Program {
    let mut p = crate::soroban::build(text).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn selected(p: &Program, name: &str) -> bool {
    let mut spaces = Space::plans(p);
    Space::prepare_writebacks(p, &mut spaces);
    Space::plan_records(p, &mut spaces);
    Space::plan_packed(p, &mut spaces);
    let i = p.methods.iter().position(|m| m.name == name).unwrap();
    let packed = &spaces[i].packed;
    assert_eq!(packed.iter().any(literal), packed.iter().any(fallback));
    packed.iter().any(literal)
}

#[test]
fn preserve_real_role_checks_and_reject_mixed_or_observable_defaults() {
    let mut p = program(include_str!("../../../examples/rwa/rwa.rt"));
    assert!(selected(&p, "members"));
    let before = p.methods.clone();
    let (bytes, _) = encode(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    for (m, original) in p.methods.iter().zip(before) {
        assert_eq!(m.code, original.code);
    }

    let p = program(SOURCE);
    assert!(selected(&p, "read"));
    assert!(!selected(&p, "empty"));
    for other in [
        SOURCE.replace("unwrap_or(vec![&e])", "unwrap_or(vec![&e, k])"),
        SOURCE.replace("unwrap_or(vec![&e])", "unwrap_or(Vec::new(&e))"),
        SOURCE.replace(
            "impl C {",
            "impl C { pub fn raw(e: Env, k: u32) -> u64 { Self::read(e, k).to_val().get_payload() }",
        ),
    ] {
        assert!(!selected(&program(&other), "read"), "{other}");
    }

    let method = p.methods.iter().position(|m| m.name == "read").unwrap();
    let pair = p.methods[method]
        .code
        .windows(2)
        .find(|steps| matches!(steps,[Step::Call(a),Step::Call(b)] if literal(a) && fallback(b)))
        .unwrap();
    for other in pair {
        let mut alternate = program(SOURCE);
        alternate.methods[method]
            .code
            .push(Step::If(vec![], vec![Step::Block(vec![other.clone()])]));
        let mut spaces = (0..p.methods.len())
            .map(|_| Space::default())
            .collect::<Vec<_>>();
        plan(&alternate, &mut spaces);
        assert!(spaces[method].packed.is_empty());
    }
}

#[derive(Default)]
struct Trace {
    row: Option<i64>,
    calls: Vec<&'static str>,
}

fn imports(engine: &Engine) -> Linker<Trace> {
    let mut link = Linker::new(engine);
    link.func_wrap(
        "l",
        "0",
        |mut c: Caller<'_, Trace>, key: i64, domain: i64| {
            assert_eq!((key, domain), (u32val(9), 1));
            c.data_mut().calls.push("has");
            i64::from(c.data().row.is_some())
        },
    )
    .unwrap();
    link.func_wrap(
        "l",
        "1",
        |mut c: Caller<'_, Trace>, key: i64, domain: i64| {
            assert_eq!((key, domain), (u32val(9), 1));
            c.data_mut().calls.push("get");
            c.data().row.unwrap()
        },
    )
    .unwrap();
    link.func_wrap("v", "_", |mut c: Caller<'_, Trace>| {
        c.data_mut().calls.push("new");
        75i64
    })
    .unwrap();
    link
}

#[test]
fn allocate_only_after_a_miss_and_never_before_a_failed_decode() {
    let engine = Engine::default();
    let link = imports(&engine);
    let mut p = program(SOURCE);
    let old = p.methods.clone();
    for goal in [OptimizationGoal::Memory, OptimizationGoal::Cpu] {
        p.defs.optimization = goal;
        let (bytes, _) = encode(&p).unwrap();
        lift::decode(&mut p, &bytes).unwrap();
        for (m, original) in p.methods.iter().zip(&old) {
            assert_eq!(m.code, original.code);
        }
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut store = Store::new(&engine, Trace::default());
        let guest = link.instantiate_and_start(&mut store, &module).unwrap();
        let empty = guest.get_typed_func::<(), i64>(&store, "empty").unwrap();
        assert_eq!(empty.call(&mut store, ()).unwrap(), 75);
        assert_eq!(store.data().calls, ["new"]);
        let read = guest.get_typed_func::<i64, i64>(&store, "read").unwrap();
        let vector = (3i64 << 32) | 75;
        for (row, expected) in [
            (Some(vector), Some(vector)),
            (None, Some(75)),
            (Some(2), None),
            (Some(vector | 256), None),
            (Some(76), None),
        ] {
            store.data_mut().row = row;
            store.data_mut().calls.clear();
            let out = read.call(&mut store, u32val(9));
            assert_eq!(
                store.data().calls,
                ["has", if row.is_some() { "get" } else { "new" }]
            );
            match expected {
                Some(value) => assert_eq!(out.unwrap(), value),
                None => assert_eq!(
                    out.unwrap_err().as_trap_code(),
                    Some(TrapCode::UnreachableCodeReached)
                ),
            }
        }
    }
}
