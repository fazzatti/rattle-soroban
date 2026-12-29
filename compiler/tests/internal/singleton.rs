use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Linker, Module, Store};

fn program(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn guest(methods: &str) -> Program {
    program(&format!(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl,Env,Map,Val,Vec}};
        #[contract] pub struct Entries;
        #[contractimpl] impl Entries {{ {methods} }}"
    ))
}

fn module(mut p: Program, goal: OptimizationGoal, engine: &Engine) -> Module {
    p.defs.optimization = goal;
    let original = p.methods.clone();
    let (wasm, _) = encode(&p).unwrap();
    lift::decode(&mut p, &wasm).unwrap();
    for (actual, expected) in p.methods.iter().zip(original) {
        assert_eq!(actual.code, expected.code);
    }
    Module::new(engine, &wasm[..]).unwrap()
}

fn imported(m: &Module, name: &str) -> bool {
    let (_, ns, field, ..) = *host::get(name).unwrap();
    m.imports().any(|i| (i.module(), i.name()) == (ns, field))
}

#[test]
fn scalar_lanes_preserve_all_bits_tags_and_checked_misses() {
    let mut methods = String::new();
    let cases = [
        (
            "unsigned",
            "u32",
            "u32",
            4i64,
            adapters::u32val(u32::MAX as usize),
        ),
        ("signed", "i32", "bool", i64::MIN | 5, 0),
        ("boolean", "bool", "i32", 1, i64::MIN | 5),
    ];
    for (name, k, v, ..) in cases {
        methods.push_str(&format!(
            "pub fn {name}(e:Env,k:{k},v:{v},i:{k})->Option<{v}> {{
            let mut m:Map<{k},{v}>=Map::new(&e); m.set(k,v); m.get(i)
        }}"
        ));
    }
    let engine = Engine::default();
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let m = module(guest(&methods), goal, &engine);
        assert_eq!(m.imports().count(), 0);
        let mut store = Store::new(&engine, ());
        let vm = Linker::new(&engine)
            .instantiate_and_start(&mut store, &m)
            .unwrap();
        for (name, k, _, key, value) in cases {
            let f = vm
                .get_typed_func::<(i64, i64, i64), i64>(&store, name)
                .unwrap();
            let different = key ^ if k == "bool" { 1 } else { 1 << 32 };
            assert_eq!(f.call(&mut store, (key, value, key)).unwrap(), value);
            assert_eq!(f.call(&mut store, (key, value, different)).unwrap(), 2);
            for args in [(2, value, key), (key, 2, key), (key, value, 2)] {
                assert!(f.call(&mut store, args).is_err());
            }
        }
    }
}

#[test]
fn original_operand_order_and_first_failed_conversion_are_preserved() {
    let p = guest(
        "pub fn read(e:Env,x:Vec<u32>)->Option<u32>{
        let mut m:Map<u32,u32>=Map::new(&e);
        m.set(x.get_unchecked(0),x.get_unchecked(1));
        m.get(x.get_unchecked(2))
    }",
    );
    let engine = Engine::default();
    let m = module(p, OptimizationGoal::Memory, &engine);
    assert_eq!(m.imports().count(), 1);
    let (_, ns, field, ..) = *host::get("vec_get").unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            ns,
            field,
            |mut c: Caller<'_, (usize, usize)>, x: i64, i: i64| {
                let (next, fail) = c.data_mut();
                assert_eq!((x, i), (75, adapters::u32val(*next)));
                *next += 1;
                if *next == *fail {
                    2
                } else {
                    adapters::u32val(if *next == 2 { 99 } else { 7 })
                }
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, (0, 0));
    let vm = linker.instantiate_and_start(&mut store, &m).unwrap();
    let read = vm.get_typed_func::<i64, i64>(&store, "read").unwrap();
    assert_eq!(read.call(&mut store, 75).unwrap(), adapters::u32val(99));
    assert_eq!(store.data().0, 3);
    for fail in 1..=3 {
        *store.data_mut() = (0, fail);
        assert!(read.call(&mut store, 75).is_err());
        assert_eq!(store.data().0, fail);
    }
}

#[test]
fn exact_imports_nested_edits_and_live_aliases_keep_sdk_maps() {
    let engine = Engine::default();
    for (init, body, expected) in [
        ("host::map_new()", "m.set(k,v); m.get(i)", "map_new"),
        (
            "Map::new(&e)",
            "m=host::map_put(m,k,v); m.get(i)",
            "map_put",
        ),
        (
            "Map::new(&e)",
            "m.set(k,v); Some(host::map_get(m,i))",
            "map_get",
        ),
        ("Map::new(&e)", "if k==i {m.set(k,v);} m.get(i)", "map_put"),
        (
            "Map::new(&e)",
            "let old=m.clone(); m.set(k,v); old.get(i)",
            "map_has",
        ),
        (
            "Map::new(&e)",
            "m.set(k,v); m.set(i,k); m.get(i)",
            "map_put",
        ),
        (
            "Map::new(&e)",
            "m.set(k,v); let _=raw.get_payload(); m.get(i)",
            "map_get",
        ),
    ] {
        let p = guest(&format!(
            "pub fn read(e:Env,k:u32,v:u32,i:u32,raw:Val)->Option<u32>{{
            let mut m:Map<u32,u32>={init}; {body}
        }}"
        ));
        let wasm = module(p, OptimizationGoal::Memory, &engine);
        assert!(imported(&wasm, expected), "{body}");
    }
    assert!(!operands(&[Step::Drop], 0));
    assert!(touches(&Step::While(vec![], vec![]), 0));
}

#[test]
fn the_mixed_compatibility_contract_no_longer_imports_any_singleton_map_operations() {
    let p = program(include_str!("../parity/compat/contract.rt"));
    let engine = Engine::default();
    let wasm = module(p, OptimizationGoal::Memory, &engine);
    for name in ["map_new", "map_put", "map_has", "map_get"] {
        assert!(!imported(&wasm, name), "{name}");
    }
}
