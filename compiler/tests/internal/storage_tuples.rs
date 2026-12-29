use super::*;
use crate::OptimizationGoal;
use adapters::u32val;
use wasmi::{Engine, Linker, Module, Store};

const SOURCE: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, Env};
#[contract] pub struct C;
#[contractimpl] impl C {
    fn rate(env:&Env, k:u32) -> (u32, bool) {
        let store=env.storage().persistent();
        let first: Option<(u32,bool)> = store.get(&k);
        let backup: (u32,bool) = store.get(&9u32).unwrap();
        first.unwrap_or(backup)
    }
    pub fn run(env:Env,k:u32) -> u32 {
        let terms=Self::rate(&env,k);
        terms.0
    }
}";

fn program(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn planned(p: &Program) -> Vec<Space> {
    let mut spaces = Space::plans(p);
    Space::prepare_writebacks(p, &mut spaces);
    Space::plan_records(p, &mut spaces);
    spaces
}

#[test]
fn terms_checked_once_remain_private_on_the_real_royalty_path() {
    let mut p = program(include_str!("../../../examples/collectible/collectible.rt"));
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let spaces = planned(&p);
        let rate = p.methods.iter().position(|m| m.name == "rate").unwrap();
        assert_eq!(spaces[rate].offsets.len(), 2);
        let before = p.methods.clone();
        let (bytes, _) = encode(&p).unwrap();
        lift::decode(&mut p, &bytes).unwrap();
        for (a, b) in p.methods.iter().zip(before) {
            assert_eq!(a.code, b.code, "{}", a.name);
        }
        let engine = Engine::default();
        let m = Module::new(&engine, &bytes[..]).unwrap();
        let names = m
            .imports()
            .map(|site| {
                host::IMPORTS
                    .iter()
                    .find(|h| (h.1, h.2) == (site.module(), site.name()))
                    .unwrap()
                    .0
            })
            .collect::<Vec<_>>();
        assert!(!names.contains(&"vec_get"));
        assert!(names.contains(&"vec_unpack_to_linear_memory"));
    }
}

#[derive(Default)]
struct Trace {
    reads: Vec<i64>,
    destinations: Vec<usize>,
    missing: Option<i64>,
    invalid: Option<i64>,
    bad_tag: bool,
}

fn execute(goal: OptimizationGoal, trace: Trace) -> (Result<i64, wasmi::Error>, Trace) {
    let mut p = program(SOURCE);
    p.defs.optimization = goal;
    let (bytes, _) = encode(&p).unwrap();
    let engine = Engine::default();
    let m = Module::new(&engine, &bytes[..]).unwrap();
    let mut store = Store::new(&engine, trace);
    let mut link = Linker::<Trace>::new(&engine);
    for import in m.imports() {
        let name = host::IMPORTS
            .iter()
            .find(|h| (h.1, h.2) == (import.module(), import.name()))
            .unwrap()
            .0;
        link.func_new(
            import.module(),
            import.name(),
            import.ty().func().unwrap().clone(),
            move |mut c, args, out| {
                let raw = |i: usize| args[i].i64().unwrap();
                let n = |i| (raw(i) as u64 >> 32) as usize;
                let v = match name {
                    "has_contract_data" => i64::from(c.data().missing != Some(raw(0))),
                    "get_contract_data" => {
                        c.data_mut().reads.push(raw(0));
                        if c.data().bad_tag {
                            76
                        } else {
                            (raw(0) & !255) | 75
                        }
                    }
                    "vec_unpack_to_linear_memory" => {
                        assert_eq!(raw(2), u32val(2));
                        assert_eq!(raw(1) as u32, 4);
                        assert_eq!(raw(0) as u32, 75);
                        let offset = n(1);
                        assert!(offset.is_multiple_of(8));
                        let first = u32val(n(0) + 100);
                        let last = if c.data().invalid == Some(u32val(n(0))) {
                            2i64
                        } else {
                            1i64
                        };
                        let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                        mem.write(&mut c, offset, &first.to_le_bytes()).unwrap();
                        mem.write(&mut c, offset + 8, &last.to_le_bytes()).unwrap();
                        c.data_mut().destinations.push(offset);
                        2
                    }
                    _ => panic!("unexpected {name}"),
                };
                out[0] = wasmi::Val::I64(v);
                Ok(())
            },
        )
        .unwrap();
    }
    let vm = link.instantiate_and_start(&mut store, &m).unwrap();
    let f = vm.get_typed_func::<i64, i64>(&store, "run").unwrap();
    (f.call(&mut store, u32val(3)), store.into_data())
}

#[test]
fn eager_default_never_overwrites_the_primary_or_skips_an_unused_field() {
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let (result, trace) = execute(goal, Trace::default());
        assert_eq!(result.unwrap(), u32val(103));
        assert_eq!(trace.reads, [u32val(3), u32val(9)]);
        assert_eq!(trace.destinations.len(), 2);
        assert!(trace.destinations[0].abs_diff(trace.destinations[1]) >= 16);
        let (result, trace) = execute(
            goal,
            Trace {
                missing: Some(u32val(3)),
                ..Trace::default()
            },
        );
        assert_eq!(result.unwrap(), u32val(109));
        assert_eq!(trace.reads, [u32val(9)]);
        for (trace, n) in [
            (
                Trace {
                    missing: Some(u32val(9)),
                    ..Trace::default()
                },
                1,
            ),
            (
                Trace {
                    invalid: Some(u32val(9)),
                    ..Trace::default()
                },
                2,
            ),
            (
                Trace {
                    invalid: Some(u32val(3)),
                    ..Trace::default()
                },
                1,
            ),
            (
                Trace {
                    bad_tag: true,
                    ..Trace::default()
                },
                0,
            ),
        ] {
            let (result, trace) = execute(goal, trace);
            assert_eq!(
                result.unwrap_err().as_trap_code(),
                Some(wasmi::TrapCode::UnreachableCodeReached)
            );
            assert_eq!(trace.destinations.len(), n);
        }
    }
}

#[test]
fn tuple_reads_keep_host_vectors_when_a_reader_owns_a_private_frame() {
    let p = program(SOURCE);
    let rate = p.methods.iter().position(|m| m.name == "rate").unwrap();
    let reader = p.methods.iter().position(|m| m.name == "run").unwrap();
    assert_eq!(planned(&p)[rate].offsets.len(), 2);

    let mut spaces = Space::plans(&p);
    Space::prepare_writebacks(&p, &mut spaces);
    // The caller is already using the transfer area. A hidden pointer
    // returned by the loader must never escape into this frame.
    spaces[reader].enabled = true;
    Space::plan_records(&p, &mut spaces);
    assert!(spaces[rate].offsets.is_empty());
    assert!(spaces[rate].records.iter().all(|c| lookup(c).is_none()));
    assert!(!spaces[reader]
        .records
        .iter()
        .any(|c| matches!(c.op, Op::Field(_))));
}

#[test]
fn public_escape_nested_words_and_duplicate_calls_keep_real_vectors() {
    for source in [
        SOURCE
            .replace("-> u32 {", "-> (u32,bool) {")
            .replace("terms.0", "terms"),
        SOURCE.replace(
            "terms.0",
            "let again=Self::rate(&env,1u32); terms.0 + again.0",
        ),
        SOURCE.replace("bool", "Option<bool>"),
    ] {
        let p = program(&source);
        let spaces = planned(&p);
        assert!(!spaces
            .iter()
            .any(|s| s.records.iter().any(|c| lookup(c).is_some())));
    }
}

#[test]
fn role_keys_reuse_the_same_symbol_for_reads_and_ttl() {
    let mut p = program(include_str!("../../../examples/rwa/rwa.rt"));
    let spaces = planned(&p);
    let i = p
        .methods
        .iter()
        .position(|m| m.name == "active_members")
        .unwrap();
    assert!(spaces[i]
        .records
        .iter()
        .chain(&spaces[i].prepared)
        .any(|c| matches!(&c.op,Op::Variant(tag) if tag=="Members") && c.args == [Ty::Symbol]));
    let before = p.methods[i].code.clone();
    let (bytes, _) = encode(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[i].code, before);
}
