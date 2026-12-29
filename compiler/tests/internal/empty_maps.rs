use super::*;
use adapters::u32val;
use wasmi::{Caller, Engine, Linker, Module, Store};

const DENSE: &str = "map_new_from_linear_memory";
const SPARSE: &str = "sparse_map_new_from_linear_memory";
const SINGLE: &str = "map_new";

fn guest(extra: &str) -> Vec<u8> {
    let mut p = crate::soroban::build(&format!(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl,Env,Map,Val}};
        #[contract] pub struct Dictionary;
        #[contractimpl] impl Dictionary {{
            pub fn empty(env:Env)->Map<u32,Val> {{ Map::new(&env) }}
            pub fn fill(env:Env, key:u32, value:Val)->Map<u32,Val> {{
                let mut m: Map<u32,Val> = Map::new(&env);
                m.set(key,value);
                m.set(1u32,value);
                m
            }}
            {extra}
        }}
    "
    ))
    .unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let before = p.methods.clone();
    let wasm = emit(&p).unwrap();
    lift::decode(&mut p, &wasm).unwrap();
    for (m, original) in p.methods.iter().zip(before) {
        assert_eq!(m.code, original.code);
    }
    wasm
}

type Trace = Vec<(&'static str, Vec<i64>)>;

fn handle(n: usize) -> i64 {
    ((2 * n as i64 - 1) << 32) | 76
}

#[test]
fn only_an_existing_bulk_import_can_replace_an_empty_map() {
    for (table, explicit) in [
        (Some(DENSE), false),
        (Some(SPARSE), false),
        (Some(DENSE), true),
        (Some(SPARSE), true),
        (None, false),
    ] {
        let mut extra = String::new();
        if let Some(name) = table {
            extra.push_str(&format!(
                "pub fn table(k:u32,v:u32,n:u32)->Map<Val,Val> {{host::{name}(k,v,n)}}"
            ));
        }
        if explicit {
            extra.push_str("pub fn raw()->Map<Val,Val> {host::map_new()}");
        }
        let bytes = guest(&extra);
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let constructor = if explicit {
            SINGLE
        } else {
            table.unwrap_or(SINGLE)
        };
        let mut linker = Linker::<Trace>::new(&engine);
        for name in [SINGLE, DENSE, SPARSE, "map_put"] {
            let (_, ns, field, ..) = *host::get(name).unwrap();
            let imported = module
                .imports()
                .any(|i| (i.module(), i.name()) == (ns, field));
            assert_eq!(
                imported,
                name == constructor || Some(name) == table || name == "map_put",
                "{extra} {name}"
            );
            if name == SINGLE {
                linker
                    .func_wrap(ns, field, |mut c: Caller<'_, Trace>| {
                        c.data_mut().push((SINGLE, vec![]));
                        handle(c.data().len())
                    })
                    .unwrap();
            } else {
                linker
                    .func_wrap(
                        ns,
                        field,
                        move |mut c: Caller<'_, Trace>, a: i64, b: i64, d: i64| {
                            c.data_mut().push((name, vec![a, b, d]));
                            handle(c.data().len())
                        },
                    )
                    .unwrap();
            }
        }
        let mut store = Store::new(&engine, Trace::new());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let empty = instance.get_typed_func::<(), i64>(&store, "empty").unwrap();
        let fill = instance
            .get_typed_func::<(i64, i64), i64>(&store, "fill")
            .unwrap();
        let args = if constructor == SINGLE {
            vec![]
        } else {
            vec![u32val(0); 3]
        };
        assert_eq!(empty.call(&mut store, ()).unwrap(), handle(1));
        // Two updates in descending key order. Even with a sparse bulk
        // constructor, an ordinary map entry must retain a Void value.
        assert_eq!(fill.call(&mut store, (u32val(7), 2)).unwrap(), handle(4));
        assert_eq!(
            store.data(),
            &[
                (constructor, args.clone()),
                (constructor, args),
                ("map_put", vec![handle(2), u32val(7), 2]),
                ("map_put", vec![handle(3), u32val(1), 2]),
            ]
        );
        if let Some(name) = table {
            let t = instance
                .get_typed_func::<(i64, i64, i64), i64>(&store, "table")
                .unwrap();
            let input = (u32val(16), u32val(32), u32val(2));
            assert_eq!(t.call(&mut store, input).unwrap(), handle(5));
            assert_eq!(store.data()[4], (name, vec![input.0, input.1, input.2]));
        }
        if explicit {
            let raw = instance.get_typed_func::<(), i64>(&store, "raw").unwrap();
            assert_eq!(raw.call(&mut store, ()).unwrap(), handle(6));
            assert_eq!(store.data()[5], (SINGLE, vec![]));
        }
    }
}

#[test]
fn dense_preference_mixed_arity_and_internal_relocations_are_independent() {
    use I::{Call as Invoke, I64Const as K};
    let mut pool = Pool {
        hosts: vec![
            SINGLE,
            "vec_new",
            SPARSE,
            "vec_new_from_linear_memory",
            DENSE,
            "map_len",
        ],
        ..Pool::default()
    };
    let mut body = Adapter {
        ops: vec![Invoke(0), Invoke(0), Invoke(1), K(37), Invoke(5), Invoke(2)],
        checks: vec![(1, 0)],
        dynamic: vec![3],
        ..Adapter::default()
    };
    pool.merge_empty(&Layout::default(), std::slice::from_mut(&mut body));
    assert_eq!(
        pool.hosts,
        [SPARSE, "vec_new_from_linear_memory", DENSE, "map_len"]
    );
    assert_eq!(body.checks, [(4, 0)]);
    assert_eq!(body.dynamic, [8]);
    assert!(matches!(
        body.ops.as_slice(),
        [
            K(4),
            K(4),
            K(4),
            Invoke(2),
            Invoke(0),
            K(4),
            K(4),
            Invoke(1),
            K(37),
            Invoke(3),
            Invoke(0)
        ]
    ));
}
