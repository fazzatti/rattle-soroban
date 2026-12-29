use super::*;
use crate::OptimizationGoal;
use wasmparser::{Parser, Payload};

#[path = "page_vectors.rs"]
mod page_vectors;

fn token() -> Program {
    let mut p = crate::soroban::build(include_str!("../../../examples/sep41/token.rt")).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn pages(wasm: &[u8]) -> u64 {
    Parser::new(0)
        .parse_all(wasm)
        .find_map(|p| match p.unwrap() {
            Payload::MemorySection(memories) => {
                Some(memories.into_iter().next().unwrap().unwrap().initial)
            }
            _ => None,
        })
        .unwrap()
}

#[test]
fn getter_paths_skip_initialization_and_writers_initialize_once() {
    let mut p = token();
    let original: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    let (ordinary, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, 15);
    assert_eq!(pages(&ordinary), 1);
    assert_eq!(layout.event_maps.len(), 1);
    assert!(
        matches!(&layout.helpers[*layout.event_maps.first().unwrap()],Helper::Typed(Call{
        op:Op::Pack(keys), ret:Ty::Named(name), ..
    }) if name=="AllowanceData" && keys==&["amount","live_until_ledger"])
    );
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(pages(&wasm), 0);
    // The sparse record view checks membership before each map_get.
    assert_eq!(layout.imports, 18);
    assert!(layout.key_globals);
    let flags: Vec<_> = Parser::new(0)
        .parse_all(&wasm)
        .filter_map(|p| match p.unwrap() {
            Payload::GlobalSection(g) => Some(g),
            _ => None,
        })
        .flatten()
        .map(|g| g.unwrap().ty.mutable)
        .collect();
    assert_eq!(flags.len(), layout.globals.len());
    assert_eq!(&flags[..3], &[true; 3]);
    assert!(flags[3..].iter().all(|mutable| !mutable));
    assert_eq!(
        layout.page_views,
        BTreeSet::from([Ty::Named("Metadata".into())])
    );
    let pages: Vec<_> = p
        .methods
        .iter()
        .zip(&layout.sites)
        .filter_map(|(m, sites)| {
            let count = sites
                .iter()
                .filter(|site| matches!(site.action, Action::Initialize(_)))
                .count();
            assert!(count <= 1);
            (count == 1).then_some(m.name.as_str())
        })
        .collect();
    assert_eq!(
        pages,
        [
            "__constructor",
            "allowance",
            "approve",
            "transfer_from",
            "burn",
            "burn_from"
        ]
    );
    assert!(lift::decode(&mut p, &ordinary)
        .unwrap_err()
        .contains("canonical"));
    lift::decode(&mut p, &wasm).unwrap();
    for (m, source) in p.methods.iter().zip(original) {
        assert_eq!(m.code, source, "{}", m.name);
    }
    p.defs.optimization = OptimizationGoal::Cpu;
    assert!(lift::decode(&mut p, &wasm).is_err());
}

#[test]
fn a_scalar_route_can_stay_empty_until_the_first_string_literal() {
    use wasmi::{Caller, Engine, Linker, Module, Store};

    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract, contractimpl, Env, String};
        #[contract] pub struct Greeting;
        #[contractimpl] impl Greeting {
            pub fn identity(n:u32) -> u32 { n }
            pub fn hello(env:Env) -> String { String::from_str(&env,"Hello, World!") }
        }"#,
    )
    .unwrap();
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(pages(&wasm), 0);
    assert_eq!(layout.imports, 1);
    lift::decode(&mut p, &wasm).unwrap();
    let mut changed = wasm.clone();
    let at = Parser::new(0)
        .parse_all(&wasm)
        .find_map(|p| match p.unwrap() {
            Payload::MemorySection(r) => Some(r.range().end - 1),
            _ => None,
        })
        .unwrap();
    changed[at] = 1;
    assert!(lift::decode(&mut p, &changed).is_err());

    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("b", "i", |caller: Caller<'_, ()>, start: i64, len: i64| {
            assert_eq!(len, u32val(13));
            let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
            let pos = (start as u64 >> 32) as usize;
            assert_eq!(&memory.data(&caller)[pos..pos + 13], b"Hello, World!");
            1i64 << 33 | 73
        })
        .unwrap();
    let mut store = Store::new(&engine, ());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let memory = instance.get_memory(&store, "memory").unwrap();
    let cold = instance
        .get_typed_func::<i64, i64>(&store, "identity")
        .unwrap();
    let hello = instance.get_typed_func::<(), i64>(&store, "hello").unwrap();
    assert_eq!(cold.call(&mut store, u32val(8)).unwrap(), u32val(8));
    assert_eq!(memory.data(&store).len(), 0);
    for _ in 0..2 {
        assert_eq!(hello.call(&mut store, ()).unwrap(), 1i64 << 33 | 73);
        assert_eq!(memory.data(&store).len(), 65536);
        assert_eq!(cold.call(&mut store, u32val(1)).unwrap(), u32val(1));
    }
}

#[test]
fn no_initializer_for_pure_arithmetic_or_when_all_paths_need_memory() {
    let mut p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn run(n:u32)->u32 { n.wrapping_add(1) }",
    )
    .unwrap();
    let (ordinary, _) = encode(&p).unwrap();
    assert_eq!(pages(&ordinary), 1);
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(pages(&wasm), 0);
    assert!(!layout.helpers.contains(&Helper::Page));
    lift::decode(&mut p, &wasm).unwrap();
    let mut single =
        crate::soroban::build(include_str!("../../../examples/hello-world/hello.rt")).unwrap();
    single.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&single).unwrap();
    assert_eq!(pages(&wasm), 1);
    assert!(!layout.helpers.contains(&Helper::Page));
}

#[test]
fn a_guard_must_dominate_every_direct_read_in_its_arm() {
    let pool = Pool::default();
    let load = I::I64Load(w::MemArg {
        offset: 0,
        align: 3,
        memory_index: 0,
    });
    let branch = I::If(Block::Empty);
    let mut adapter = Adapter::default();
    assert_eq!(arm(&pool, &adapter), None);
    adapter.ops = vec![branch.clone(), I::End, load.clone()];
    assert_eq!(arm(&pool, &adapter), None);
    for exit in [I::Else, I::End] {
        adapter.ops = vec![branch.clone(), load.clone(), exit, load.clone()];
        assert_eq!(arm(&pool, &adapter), None);
    }
    adapter.ops = vec![
        I::Call(4),
        branch.clone(),
        load.clone(),
        branch,
        I::Else,
        I::End,
        load,
        I::Call(2),
        I::End,
    ];
    adapter.checks = vec![(0, 4), (7, 2)];
    assert_eq!(arm(&pool, &adapter), Some(2));
    guard(&mut adapter, 2, 5);
    assert_eq!(adapter.checks, [(0, 4), (2, 5), (9, 2)]);
    assert!(matches!(adapter.ops[2..4], [I::Call(5), I::Drop]));
}

#[test]
fn ineligible_buffer_consumers_and_dynamic_offsets_are_conservative() {
    let p = token();
    let mut spaces = linear::Space::plans(&p);
    linear::Space::prepare_writebacks(&p, &mut spaces);
    linear::Space::plan_records(&p, &mut spaces);
    let mut l = Layout::default();
    for (m, s) in p.methods.iter().zip(&spaces) {
        l.collect(&m.code, s);
    }
    let eligible = plan(&p.defs, &l, &[], 1024);
    assert_eq!(eligible.len(), 1);
    assert!(plan(&p.defs, &l, &[], 1025).is_empty());
    assert!(plan(
        &p.defs,
        &l,
        &[Adapter {
            dynamic: vec![1],
            ..Adapter::default()
        }],
        0
    )
    .is_empty());
    for h in [
        Helper::ArrayInput,
        Helper::Buffer(Call {
            op: Op::FreshBytes,
            args: vec![Ty::Bytes],
            ret: Ty::Bytes,
        }),
        Helper::Typed(Call {
            op: Op::Host("bytes_copy_to_linear_memory".into()),
            args: vec![],
            ret: Ty::Void,
        }),
        Helper::Typed(Call {
            op: Op::Check,
            args: vec![Ty::Array(Box::new(Ty::U32), 2)],
            ret: Ty::Void,
        }),
    ] {
        l.helpers.push(h);
        assert!(plan(&p.defs, &l, &[], 0).is_empty());
        l.helpers.pop();
    }
    l.helpers
        .retain(|h| !matches!(h,Helper::Buffer(Call{op:Op::Field(key),..}) if key=="symbol"));
    assert!(plan(&p.defs, &l, &[], 0).is_empty());
}

#[test]
fn raw_memory_public_unpack_and_large_layouts_keep_eager_pages() {
    let p = token();
    let pool = Pool::default();
    let mut layout = Layout::default();
    let root = Dependencies::of(
        p.methods.iter().find(|f| f.name == "balance").unwrap(),
        &[],
        &[],
        false,
    );
    let roots = [root];
    let allowed = |pool: &Pool, layout: &Layout, bodies: &[Adapter], size| {
        select(
            &p,
            pool,
            layout,
            bodies,
            &roots,
            size,
            &[linear::Space::default()],
        )
        .is_some()
    };
    assert!(allowed(&pool, &layout, &[], 65536));
    assert!(!allowed(&pool, &layout, &[], 65537));
    assert!(!allowed(
        &Pool {
            data: vec![0; 1025],
            ..Pool::default()
        },
        &layout,
        &[],
        0
    ));
    layout.helpers.push(Helper::Typed(Call {
        op: Op::Host("bytes_new_from_linear_memory".into()),
        args: vec![Ty::U32, Ty::U32],
        ret: Ty::Bytes,
    }));
    assert!(!allowed(&pool, &layout, &[Adapter::default()], 0));

    // The second route could stay cold, but page::emit would run too
    // late for the first route's public argument unpack.
    layout.helpers[0] = Helper::ArrayInput;
    let entry = Dependencies::of(
        p.methods.iter().find(|f| f.name == "name").unwrap(),
        &[1],
        &[],
        false,
    );
    let [cold] = roots;
    assert!(select(
        &p,
        &pool,
        &layout,
        &[Adapter::default()],
        &[entry, cold],
        0,
        &[linear::Space::default(), linear::Space::default()]
    )
    .is_none());
}

#[test]
fn a_literal_load_in_a_private_leaf_warms_its_caller_only() {
    use wasmi::{Engine, Linker, Module, Store};
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
        #![soroban]
        fn leaf(row:[u32;2],right:bool)->u32 {
            let [x,y]=row.each_ref();
            if right { *y } else { *x }
        }
        #[contract] pub fn pick(n:u32)->u32 { leaf([n,7],n==0) }
        #[contract] pub fn scalar(n:u32)->u32 { n }"#,
    )
    .unwrap();
    p.defs.optimization = OptimizationGoal::Memory;
    let leaf = p.methods.iter().position(|m| m.name == "leaf").unwrap();
    let spaces = linear::Space::plans(&p);
    let direct = Layout::default().collect(&p.methods[leaf].code, &spaces[leaf]);
    assert!(direct);

    // Omit all adapters to isolate the direct load's contribution. Then
    // try each of the two independent sources of a private memory demand.
    let expected = BTreeSet::from(["leaf", "pick"]);
    let roots = |direct, uses: &[usize]| {
        p.methods
            .iter()
            .enumerate()
            .map(|(id, m)| {
                Dependencies::of(
                    m,
                    if id == leaf { uses } else { &[] },
                    &[],
                    id == leaf && direct,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(reach(&[], &roots(direct, &[]), vec![]), expected);
    let mut layout = Layout::default();
    layout.helpers.push(Helper::ArrayInput);
    let required = |layout: &Layout, body: Adapter| {
        select(
            &p,
            &Pool::default(),
            layout,
            &[body],
            &roots(false, &[1]),
            32,
            &linear::Space::plans(&p),
        )
        .unwrap()
        .warm
    };
    assert_eq!(required(&layout, Adapter::default()), expected);
    layout.helpers[0] = Helper::Typed(Call {
        op: Op::CopySlice,
        args: vec![Ty::Bytes, Ty::U32, Ty::Bytes],
        ret: Ty::Bytes,
    });
    assert_eq!(
        required(
            &layout,
            Adapter {
                ops: vec![K(0)],
                dynamic: vec![0],
                ..Adapter::default()
            }
        ),
        expected
    );

    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(pages(&wasm), 0);
    assert!(!layout.fixed_reads.is_empty());
    lift::decode(&mut p, &wasm).unwrap();
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let memory = instance.get_memory(&store, "memory").unwrap();
    let scalar = instance
        .get_typed_func::<i64, i64>(&store, "scalar")
        .unwrap();
    let pick = instance.get_typed_func::<i64, i64>(&store, "pick").unwrap();
    assert_eq!(scalar.call(&mut store, u32val(47)).unwrap(), u32val(47));
    assert_eq!(memory.data(&store).len(), 0);
    for (n, answer) in [(0, 7), (9, 9)] {
        assert_eq!(pick.call(&mut store, u32val(n)).unwrap(), u32val(answer));
        assert_eq!(memory.data(&store).len(), 65536);
    }
}

#[test]
fn scratch_growth_preserves_the_first_page_and_initializes_literals_before_use() {
    use wasmi::{Caller, Engine, Linker, Module, Store};
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,Bytes,Env,String};
        #[contract] pub struct Pages;
        #[contractimpl] impl Pages {
            pub fn scalar(n:u32)->u32 { n }
            pub fn label(e:Env)->String { String::from_str(&e,"resident") }
            pub fn patch(dst:Bytes,src:Bytes)->Bytes {
                let data=src.to_buffer::<65536>();
                let mut out=dst;
                out.copy_from_slice(2,data.as_slice());
                out
            }
        }"#,
    )
    .unwrap();
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(pages(&wasm), 0);
    assert!(layout.helpers.contains(&Helper::Page));
    lift::decode(&mut p, &wasm).unwrap();

    const DST: i64 = 72;
    const SRC: i64 = 1 << 32 | 72;
    const PATCHED: i64 = 2 << 32 | 72;
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("b", "8", |c: Caller<'_, usize>, h: i64| {
            assert_eq!(h, SRC);
            u32val(*c.data())
        })
        .unwrap();
    linker
        .func_wrap(
            "b",
            "1",
            |mut c: Caller<'_, usize>, h: i64, offset: i64, ptr: i64, len: i64| {
                assert_eq!((h, offset, len), (SRC, u32val(0), u32val(*c.data())));
                assert_eq!(ptr as u32, 4);
                let address = (ptr as u64 >> 32) as usize;
                assert!(address >= 8);
                let input = vec![0xa5; *c.data()];
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                mem.write(&mut c, address, &input).unwrap();
                2i64
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "b",
            "2",
            |c: Caller<'_, usize>, h: i64, offset: i64, ptr: i64, len: i64| {
                assert_eq!((h, offset, len), (DST, u32val(2), u32val(*c.data())));
                assert_eq!(ptr as u32, 4);
                let mut bytes = vec![0; *c.data()];
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                mem.read(&c, (ptr as u64 >> 32) as usize, &mut bytes)
                    .unwrap();
                assert_eq!(bytes, vec![0xa5; *c.data()]);
                PATCHED
            },
        )
        .unwrap();
    linker
        .func_wrap("b", "i", |c: Caller<'_, usize>, ptr: i64, len: i64| {
            assert_eq!(len, u32val(8));
            let pos = (ptr as u64 >> 32) as usize;
            let mem = c.get_export("memory").unwrap().into_memory().unwrap();
            assert_eq!(&mem.data(&c)[pos..pos + 8], b"resident");
            73i64
        })
        .unwrap();
    let mut store = Store::new(&engine, 0usize);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let memory = instance.get_memory(&store, "memory").unwrap();
    let scalar = instance
        .get_typed_func::<i64, i64>(&store, "scalar")
        .unwrap();
    let patch = instance
        .get_typed_func::<(i64, i64), i64>(&store, "patch")
        .unwrap();
    let label = instance.get_typed_func::<(), i64>(&store, "label").unwrap();
    assert_eq!(scalar.call(&mut store, u32val(1)).unwrap(), u32val(1));
    assert_eq!(memory.data(&store).len(), 0);
    // The dynamic operation is deliberately first. Growing uninitialized
    // scratch instead of running the initializer would lose "resident".
    for (size, count) in [(2, 1), (65536, 2), (0, 2)] {
        *store.data_mut() = size;
        assert_eq!(patch.call(&mut store, (DST, SRC)).unwrap(), PATCHED);
        assert_eq!(label.call(&mut store, ()).unwrap(), 73);
        assert_eq!(memory.data(&store).len(), count * 65536);
    }
    *store.data_mut() = 65537;
    assert!(patch.call(&mut store, (DST, SRC)).is_err());
    assert_eq!(memory.data(&store).len(), 2 * 65536);
}

#[test]
fn explicit_guest_memory_addresses_keep_the_entire_module_eager() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
        #![soroban]
        fn inspect(at:u32)->Bytes { host::bytes_new_from_linear_memory(at,8) }
        #[contract] pub fn raw(at:u32)->Bytes{inspect(at)}
        #[contract] pub fn scalar(n:u32)->u32{n}"#,
    )
    .unwrap();
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(pages(&wasm), 1);
    assert!(!layout.helpers.contains(&Helper::Page));
    lift::decode(&mut p, &wasm).unwrap();
}

#[test]
fn only_an_empty_constructor_at_zero_is_safe_without_memory() {
    for name in [
        "map_new_from_linear_memory",
        "sparse_map_new_from_linear_memory",
    ] {
        let pool = Pool {
            hosts: vec![name],
            ..Pool::default()
        };
        for (words, needed) in [
            (&[0, 0, 0][..], false),
            (&[1, 0, 0], true),
            (&[0, 1, 0], true),
            (&[0, 0, 1], true),
            (&[0, 0], true),
        ] {
            let body = Adapter {
                ops: words
                    .iter()
                    .map(|&v| K(u32val(v)))
                    .chain([I::Call(0)])
                    .collect(),
                ..Adapter::default()
            };
            assert_eq!(needs_page(&pool, &body, false), needed);
        }
    }
    let pool = Pool {
        hosts: vec!["vec_new_from_linear_memory"],
        ..Pool::default()
    };
    for (ptr, len, need) in [(0, 0, false), (0, 1, true), (1, 0, true)] {
        let body = Adapter {
            ops: vec![K(u32val(ptr)), K(u32val(len)), I::Call(0)],
            ..Adapter::default()
        };
        assert_eq!(needs_page(&pool, &body, false), need);
    }
}

#[test]
fn initializer_is_resolved_to_its_own_retained_body_after_relocation() {
    let mut layout = Layout::default();
    let init = layout.intern(Helper::Page);
    let other = layout.intern(Helper::Pack(Ty::I128));
    layout.imports = 2;
    layout.retained = vec![other as usize, init as usize];
    assert_eq!(target(&layout, None).unwrap(), None);
    assert!(target(&layout, Some(init)).is_err());
    for bad in [
        Binding::Identity,
        Binding::Call(0),
        Binding::Call(2),
        Binding::Call(4),
    ] {
        layout.bindings = vec![bad];
        assert!(target(&layout, Some(init)).is_err());
    }
    layout.bindings = vec![Binding::Call(3)];
    assert_eq!(target(&layout, Some(init)).unwrap(), Some(3));
}

#[test]
fn only_small_vectors_can_skip_a_page_and_warm_vectors_still_use_one_bulk_call() {
    use wasmi::{Caller, Engine, Linker, Module, Store};
    for mixed in [false, true] {
        let mut src = String::from(
            "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn pair(x:u32)->(u32,u32) { (x,7) }",
        );
        if mixed {
            src.push_str("\n#[contract] pub fn bulk(x:u32)->(u32,u32,u32,u32,u32,u32,u32) { (x,2,3,4,5,6,7) }");
            let mut fallback = crate::soroban::build(&src).unwrap();
            fallback.defs.optimization = OptimizationGoal::Memory;
            let (eager, layout) = encode(&fallback).unwrap();
            assert_eq!((pages(&eager), layout.imports), (1, 1));
            src.push_str("\nuse soroban_sdk::Vec;\n#[contract] pub fn append(v:Vec<u32>,x:u32)->Vec<u32> { let mut out=v; out.push_back(x); out }");
        }
        let mut p = crate::soroban::build(&src).unwrap();
        let (ordinary, base) = encode(&p).unwrap();
        assert_eq!((pages(&ordinary), base.imports), (1, 1 + u32::from(mixed)));
        p.defs.optimization = OptimizationGoal::Memory;
        let (wasm, layout) = encode(&p).unwrap();
        assert_eq!((pages(&wasm), layout.imports), (0, 2));
        assert_eq!(layout.helpers.contains(&Helper::Page), mixed);
        lift::decode(&mut p, &wasm).unwrap();
        #[derive(Default)]
        struct Calls {
            lengths: Vec<usize>,
            values: Vec<i64>,
        }
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        let (_, module_id, name, ..) = *host::get("vec_new").unwrap();
        linker
            .func_wrap(module_id, name, move |mut c: Caller<'_, Calls>| {
                assert!(!mixed);
                c.data_mut().values.clear();
                75i64
            })
            .unwrap();
        let (_, module_id, name, ..) = *host::get("vec_new_from_linear_memory").unwrap();
        linker
            .func_wrap(
                module_id,
                name,
                |mut c: Caller<'_, Calls>, start: i64, len: i64| {
                    let n = (len as u64 >> 32) as usize;
                    let at = (start as u64 >> 32) as usize;
                    assert_eq!((start as u32, len as u32), (4, 4));
                    let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                    let values = mem.data(&c)[at..at + 8 * n]
                        .chunks_exact(8)
                        .map(|x| i64::from_le_bytes(x.try_into().unwrap()))
                        .collect();
                    c.data_mut().lengths.push(n);
                    c.data_mut().values = values;
                    75i64
                },
            )
            .unwrap();
        let (_, module_id, name, ..) = *host::get("vec_push_back").unwrap();
        linker
            .func_wrap(
                module_id,
                name,
                |mut c: Caller<'_, Calls>, v: i64, x: i64| {
                    assert_eq!(v, 75 | (c.data().values.len() as i64) << 32);
                    c.data_mut().values.push(x);
                    75i64 | (c.data().values.len() as i64) << 32
                },
            )
            .unwrap();
        let mut store = Store::new(&engine, Calls::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let pair = instance.get_typed_func::<i64, i64>(&store, "pair").unwrap();
        let mem = instance.get_memory(&store, "memory").unwrap();
        assert_eq!(pair.call(&mut store, u32val(1)).unwrap(), 75 | (2i64 << 32));
        assert_eq!(store.data().values, [u32val(1), u32val(7)]);
        assert_eq!(store.data().lengths.len(), usize::from(mixed));
        assert_eq!(mem.data(&store).len(), 0);
        if mixed {
            let bulk = instance.get_typed_func::<i64, i64>(&store, "bulk").unwrap();
            assert_eq!(bulk.call(&mut store, u32val(9)).unwrap(), 75);
            assert_eq!(mem.data(&store).len(), 65536);
            assert_eq!(store.data().values, [9, 2, 3, 4, 5, 6, 7].map(u32val));
            assert_eq!(pair.call(&mut store, u32val(8)).unwrap(), 75);
            assert_eq!(store.data().values, [8, 7].map(u32val));
            assert_eq!(store.data().lengths, [0, 7, 2]);
        }
    }
}

#[test]
fn only_exclusively_replaced_bulk_sites_can_change_the_host_signature() {
    let mut pool = Pool::default();
    let mut l = Layout::default();
    l.intern(Helper::Vector(2));
    l.intern(Helper::Vector(4));
    let plan = Selection {
        warm: BTreeSet::new(),
        vectors: 1 << 2,
    };
    let mut bodies = [Adapter::default(), Adapter::default()];
    use_empty_vector(&mut pool, &l, &bodies, &plan);
    assert!(pool.hosts.is_empty());
    pool.hosts.extend(["vec_new_from_linear_memory", "vec_new"]);
    use_empty_vector(&mut pool, &l, &bodies, &plan);
    assert_eq!(pool.hosts[0], "vec_new_from_linear_memory");
    pool.hosts.pop();
    bodies[0].ops.push(I::Call(0));
    bodies[1].ops.extend([K(4), K(4), I::Call(0)]);
    use_empty_vector(&mut pool, &l, &bodies, &plan);
    assert_eq!(pool.hosts[0], "vec_new_from_linear_memory");
    bodies[1].checks.push((2, 0));
    use_empty_vector(&mut pool, &l, &bodies, &plan);
    assert_eq!(pool.hosts, ["vec_new"]);
}

#[test]
fn an_extra_push_import_in_a_small_module_requires_a_majority() {
    let mut src = String::from(
        "#![dialect(Rust)]\n#![soroban]
        #[contract] pub fn bulk(x:u32)->(u32,u32,u32,u32,u32,u32,u32){(x,2,3,4,5,6,7)}
        #[contract] pub fn left(x:u32)->(u32,u32){(x,7)}
        #[contract] pub fn right(x:u32)->(u32,u32){(x,9)}",
    );
    for (pages_wanted, imports) in [(0, 2), (0, 1)] {
        let mut p = crate::soroban::build(&src).unwrap();
        p.defs.optimization = OptimizationGoal::Memory;
        let (bytes, layout) = encode(&p).unwrap();
        assert_eq!((pages(&bytes), layout.imports), (pages_wanted, imports));
        lift::decode(&mut p, &bytes).unwrap();
        src.push_str("\n#[contract] pub fn scalar(x:u32)->u32 {x}");
    }
}

#[test]
fn a_single_cold_constructor_never_transfers_its_cost_to_every_other_method() {
    let p = token();
    let mut l = Layout::default();
    l.intern(Helper::Vector(2));
    let ctor = p
        .methods
        .iter()
        .find(|f| f.name == "__constructor")
        .unwrap();
    let mut sample = ctor.clone();
    sample.name = "balance".to_owned();
    let load = Adapter {
        ops: vec![I::I64Store(w::MemArg {
            offset: 0,
            align: 3,
            memory_index: 0,
        })],
        ..Adapter::default()
    };
    let check = |sample: &Method, handles| {
        let mut owner = linear::Space::default();
        owner.observes_handles = handles;
        let roots = [
            Dependencies::of(ctor, &[], &[], false),
            Dependencies::of(sample, &[1], &[], false),
        ];
        select(
            &p,
            &Pool::default(),
            &l,
            std::slice::from_ref(&load),
            &roots,
            16,
            &[linear::Space::default(), owner],
        )
        .is_some()
    };
    assert!(!check(&sample, true));
    assert!(check(&sample, false));
    sample.code = vec![Step::While(vec![], vec![])];
    assert!(!check(&sample, false));
}

#[test]
fn nested_calls_cycles_and_aliased_helpers_warm_only_one_component() {
    let mut p = token();
    let mut layout = Layout::default();
    let page = layout.intern(Helper::Page);
    layout.intern(Helper::Word(Ty::I128, 0));
    layout.intern(Helper::Pack(Ty::I128));
    let mut adapters = vec![
        Adapter::default(),
        Adapter {
            ops: vec![I::Call(2)],
            checks: vec![(0, 2)],
            ..Adapter::default()
        },
        Adapter {
            ops: vec![I::I64Load(w::MemArg {
                offset: 0,
                align: 0,
                memory_index: 0,
            })],
            ..Adapter::default()
        },
    ];
    let mut pool = Pool {
        data: vec![0; 16],
        ..Pool::default()
    };
    let mut m = p.methods.pop().unwrap();
    m.name = "x".into();
    m.code = vec![Step::Block(vec![Step::While(
        vec![],
        vec![Step::Invoke("y".into())],
    )])];
    let mut n = m.clone();
    n.name = "y".into();
    n.code = vec![Step::Invoke("x".into())];
    let roots = [
        Dependencies::of(&m, &[1, 2], &[1, 2], false),
        Dependencies::of(&n, &[1, 3], &[1, 2], false),
    ];
    assert_eq!(
        install(&mut pool, &mut layout, &mut adapters, page, &roots),
        BTreeSet::from(["x", "y"])
    );
    assert!(pool.data.is_empty());
    for _ in 0..2 {
        assert!(matches!(host(&mut pool, "vec_push_back"), I::Call(0)));
    }
}
