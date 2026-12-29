use super::*;
use wasmi::{Caller, Engine, Linker, Module, Store};

const SOURCE: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, contracttype};
#[contracttype] pub struct Row { pub z: u32, pub a: u32 }
#[contract] pub struct Rows;
#[contractimpl] impl Rows {
    fn make(a: u32, z: u32) -> Row { Row { z, a } }
    fn choose(left: Row, right: Row) -> u32 {
        if left.a == right.z { left.z } else { right.a }
    }
    fn drive(x: u32, y: u32) -> u32 {
        let a = Self::make(x, 7);
        let b = Self::make(9, y);
        Self::choose(a, b)
    }
    pub fn evaluate(x: u32, y: u32) -> u32 { Self::drive(x, y) }
}";

fn program(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn constructor(p: &Program) -> Call {
    let make = p.methods.iter().find(|m| m.name == "make").unwrap();
    let Some(Step::Call(c)) = make.code.last() else {
        panic!()
    };
    assert!(matches!(c.op, Op::Pack(_)));
    c.clone()
}

fn code<'a>(p: &'a mut Program, name: &str) -> &'a mut Code {
    &mut p.methods.iter_mut().find(|m| m.name == name).unwrap().code
}

#[test]
fn only_the_private_leaf_may_produce_rows_and_no_live_callee_may_evict_them() {
    let mut p = program(SOURCE);
    let pack = constructor(&p);
    assert!(closed(&p, &pack));
    // An outer loop may run any number of complete, independent drivers.
    let invocation = Step::Invoke("drive".into());
    code(&mut p, "evaluate").push(Step::While(vec![], vec![invocation.clone()]));
    assert!(closed(&p, &pack));
    assert!(!closed(
        &Program {
            defs: Defs::default(),
            methods: vec![]
        },
        &pack
    ));
    let reject = |edit: fn(&mut Program)| {
        let mut p = program(SOURCE);
        edit(&mut p);
        assert!(!closed(&p, &pack));
    };
    reject(|p| p.defs.functions.get_mut("choose").unwrap().public = true);
    reject(|p| p.defs.functions.get_mut("make").unwrap().public = true);
    reject(|p| p.defs.functions.get_mut("make").unwrap().ret = Ty::Void);
    reject(|p| code(p, "drive").push(Step::Invoke("make".into())));
    reject(|p| code(p, "choose").push(Step::Invoke("make".into())));
    reject(|p| code(p, "choose").push(Step::Invoke("evaluate".into())));
    reject(|p| code(p, "drive").push(Step::Invoke("unknown".into())));
    reject(|p| code(p, "drive").push(Step::Bounded(vec![], vec![], 2)));
    reject(|p| code(p, "choose").push(Step::Block(vec![Step::Result])));
    reject(|p| {
        let mut read = constructor(p);
        read.op = Op::Check;
        code(p, "evaluate").push(Step::Call(read));
    });
    reject(|p| {
        let mut read = constructor(p);
        read.op = Op::ExplicitHost("map_get".into());
        read.ret = Ty::Val;
        code(p, "evaluate").push(Step::Call(read));
    });
}

#[test]
fn ordinary_and_explicit_host_uses_pin_the_index_but_relocations_do_not() {
    let p = program(SOURCE);
    let mut layout = Layout::default();
    layout.intern(Helper::Typed(constructor(&p)));
    let mut body = Adapter {
        ops: vec![I::Call(1), I::Call(2), I::Call(3)],
        checks: vec![(0, 1), (2, 3)],
        ..Default::default()
    };
    let permits = |layout: &Layout, body: &Adapter| {
        exclusive(&p, layout, std::slice::from_ref(body), 0, &[], 1)
    };
    assert!(permits(&layout, &body));
    body.checks[0].1 = 0;
    assert!(!permits(&layout, &body));
    body.checks.remove(0);
    assert!(!permits(&layout, &body));
    body.checks.insert(0, (0, 1));
    layout.helpers[0] = Helper::Vector(2);
    assert!(!permits(&layout, &body));
    let mut pool = Pool {
        hosts: vec!["map_len", "map_get", "vec_new"],
        ..Default::default()
    };
    remove(&mut pool, std::slice::from_mut(&mut body), 1);
    assert_eq!(pool.hosts, ["map_len", "vec_new"]);
    assert!(matches!(
        body.ops.as_slice(),
        [I::Call(1), I::Call(1), I::Call(3)]
    ));
}

#[derive(Default)]
struct Host {
    maps: Vec<[i64; 2]>,
    gets: usize,
}

#[test]
fn third_live_constructor_preserves_map_get_and_two_do_not_need_it() {
    let extra = SOURCE.replace(
        "Self::choose(a, b)",
        "let c = Self::make(14, 16);
         if x > y { Self::choose(a, b) } else { Self::choose(a, c) }",
    );
    for (source, fallback) in [(SOURCE, false), (extra.as_str(), true)] {
        let mut p = program(source);
        let (bytes, _) = encode(&p).unwrap();
        lift::decode(&mut p, &bytes).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut linker = Linker::<Host>::new(&engine);
        let (_, ns, op, ..) = *host::get("map_new_from_linear_memory").unwrap();
        linker
            .func_wrap(
                ns,
                op,
                |mut caller: Caller<'_, Host>, _: i64, ptr: i64, len: i64| {
                    assert_eq!(len, u32val(2));
                    let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
                    let base = (ptr as u64 >> 32) as usize;
                    let values = std::array::from_fn(|i| {
                        let at = base + i * 8;
                        i64::from_le_bytes(memory.data(&caller)[at..at + 8].try_into().unwrap())
                    });
                    let id = caller.data().maps.len() as i64;
                    caller.data_mut().maps.push(values);
                    (id << 33) | 76
                },
            )
            .unwrap();
        if fallback {
            let (_, ns, op, ..) = *host::get("map_get").unwrap();
            linker
                .func_wrap(ns, op, |mut c: Caller<'_, Host>, handle: i64, key: i64| {
                    c.data_mut().gets += 1;
                    let a = soroban_env_common::Symbol::try_from_small_bytes(b"a")
                        .unwrap()
                        .to_val();
                    let field = usize::from(key != a.get_payload() as i64);
                    c.data().maps[(handle as u64 >> 33) as usize][field]
                })
                .unwrap();
        }
        let mut store = Store::new(&engine, Host::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let evaluate = instance
            .get_typed_func::<(i64, i64), i64>(&store, "evaluate")
            .unwrap();
        for (x, y) in [(5, 5), (6, 5), (16, 16)] {
            let actual = evaluate.call(&mut store, (u32val(x), u32val(y))).unwrap();
            let expected = if fallback && x <= y {
                if x == 16 {
                    7
                } else {
                    14
                }
            } else if x == y {
                7
            } else {
                9
            };
            assert_eq!(actual, u32val(expected));
        }
        assert_eq!(store.data().maps.len(), if fallback { 9 } else { 6 });
        assert_eq!(store.data().gets, if fallback { 4 } else { 0 });
    }
}
