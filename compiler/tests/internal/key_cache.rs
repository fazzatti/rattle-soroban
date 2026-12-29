use super::*;
use wasmi::{Caller, Engine, Linker, Module, Store};

fn registry() -> Defs {
    let mut defs = Defs::default();
    for name in ["Offer", "Order"] {
        defs.types.insert(
            name.into(),
            Data::Struct(vec![
                ("owner".into(), Ty::Address),
                ("spender".into(), Ty::Address),
            ]),
        );
        defs.storage.insert(
            name.into(),
            Slot {
                domain: 1,
                layout: KeyLayout::Tagged(name.into()),
                keys: vec![Ty::Named(name.into())],
                value: Ty::I128,
            },
        );
    }
    defs
}

fn record(name: &str) -> Call {
    Call {
        op: Op::Pack(vec!["owner".into(), "spender".into()]),
        args: vec![Ty::Address; 2],
        ret: Ty::Named(name.into()),
    }
}

fn access(name: &str, method: &str) -> Call {
    let mut args = vec![Ty::Named(name.into())];
    if matches!(method, "set" | "get_or") {
        args.push(Ty::I128);
    }
    let ret = match method {
        "lookup" => Ty::Option(Box::new(Ty::I128)),
        "get" | "get_or" => Ty::I128,
        "has" => Ty::Bool,
        _ => Ty::Void,
    };
    Call {
        op: Op::Storage(name.into(), method.into()),
        args,
        ret,
    }
}

fn plan() -> (Layout, Vec<Adapter>) {
    let mut layout = Layout::default();
    for helper in [
        Helper::Vector(2),
        Helper::Typed(record("Offer")),
        Helper::Typed(record("Order")),
        Helper::Buffer(access("Offer", "lookup")),
        Helper::Keyed(access("Offer", "set")),
        Helper::Typed(access("Order", "get")),
        Helper::Typed(access("Order", "set")),
    ] {
        layout.intern(helper);
    }
    let bodies = layout
        .helpers
        .iter()
        .map(|_| Adapter {
            ops: vec![G(0), G(1), I::Call(0)],
            ..Adapter::default()
        })
        .collect();
    (layout, bodies)
}

fn slots(body: &Adapter) -> Vec<u64> {
    body.ops
        .iter()
        .filter_map(|op| match op {
            I::I64Store(mem) => {
                assert_eq!((mem.memory_index, mem.align), (0, 3));
                Some(mem.offset)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn both_access_directions_must_belong_to_the_same_single_payload_tag() {
    let mut defs = registry();
    let (mut layout, mut bodies) = plan();
    layout.helpers.truncate(5);
    bodies.truncate(5);
    let (read, write) = (layout.helpers[3].clone(), layout.helpers[4].clone());
    // Even the same payload type on two tags cannot join the read of
    // one family with a write to another.
    defs.storage.get_mut("Order").unwrap().keys = vec![Ty::Named("Offer".into())];
    for (r, w) in [
        (read.clone(), Helper::Typed(access("Order", "set"))),
        (read.clone(), Helper::Keyed(access("Offer", "remove"))),
        (Helper::Typed(access("Offer", "has")), write.clone()),
    ] {
        layout.helpers[3] = r;
        layout.helpers[4] = w;
        assert_eq!(
            reserve(&defs, &mut layout, &[], &mut bodies, &[], 128, 512),
            0
        );
    }
    layout.helpers[3] = Helper::Typed(access("Offer", "get_or"));
    layout.helpers[4] = write;
    let original = defs.storage["Offer"].clone();
    for (tag, keys) in [
        (KeyLayout::Direct, original.keys.clone()),
        (original.layout.clone(), vec![]),
        (original.layout.clone(), vec![Ty::Address; 2]),
    ] {
        defs.storage.insert(
            "Offer".into(),
            Slot {
                layout: tag,
                keys,
                ..original.clone()
            },
        );
        assert_eq!(
            reserve(&defs, &mut layout, &[], &mut bodies, &[], 128, 512),
            0
        );
    }
    defs.storage.insert("Offer".into(), original);
    assert_eq!(
        reserve(&defs, &mut layout, &[], &mut bodies, &[], 128, 512),
        48
    );
    assert_eq!(slots(&bodies[0]), [128, 136, 144]);
    assert_eq!(slots(&bodies[1]), [152, 160, 168]);
    assert!(bodies[2..].iter().all(|body| slots(body).is_empty()));
}

#[test]
fn only_the_tag_vector_and_qualifying_record_pairs_get_slots() {
    let mut defs = registry();
    let (mut layout, mut bodies) = plan();
    for other in [
        Helper::Vector(1),
        Helper::Vector(3),
        Helper::Typed(Call {
            op: Op::Pack(vec!["owner".into()]),
            ..record("Offer")
        }),
        Helper::Typed(Call {
            args: vec![Ty::Address],
            ..record("Offer")
        }),
        Helper::Typed(record("Other")),
    ] {
        layout.helpers[1] = other;
        let (_, mut adapters) = plan();
        assert_eq!(
            reserve(&defs, &mut layout, &[], &mut adapters, &[], 64, 256),
            48
        );
        assert!(slots(&adapters[1]).is_empty());
        assert_eq!(slots(&adapters[2]), [88, 96, 104]);
    }
    layout.helpers[1] = Helper::Typed(record("Offer"));
    defs.types.insert(
        "Offer".into(),
        Data::TupleStruct(vec![("0".into(), Ty::Address), ("1".into(), Ty::Address)]),
    );
    defs.types.remove("Order");
    assert_eq!(
        reserve(&defs, &mut layout, &[], &mut bodies, &[], 64, 256),
        24
    );
    assert!(bodies[1..].iter().all(|body| slots(body).is_empty()));
}

#[test]
fn reservations_skip_observers_relocations_and_partial_slots() {
    let defs = registry();
    let (mut layout, mut bodies) = plan();
    let mut spaces = [linear::Space::default(), linear::Space::default()];
    spaces[1].observes_handles = true;
    assert_eq!(
        reserve(&defs, &mut layout, &[], &mut bodies, &spaces, 128, 512),
        0
    );
    spaces[1].observes_handles = false;
    bodies[0].checks.push((2, 1));
    bodies[1].dynamic.push(0);
    assert_eq!(
        reserve(&defs, &mut layout, &[], &mut bodies, &spaces, 128, 512),
        24
    );
    assert!(slots(&bodies[0]).is_empty() && slots(&bodies[1]).is_empty());
    assert_eq!(slots(&bodies[2]), [128, 136, 144]);
    for free in [0, 23, 24, 47, 48, 72] {
        let (_, mut bodies) = plan();
        let used = reserve(&defs, &mut layout, &[], &mut bodies, &[], 128, 65536 - free);
        assert_eq!(used, free / 24 * 24);
        for (i, body) in bodies.iter().enumerate() {
            assert_eq!(!slots(body).is_empty(), i * 24 < used);
        }
    }
}

#[test]
fn bulk_constructors_read_their_own_cache_pair_unless_fields_are_reordered() {
    let defs = registry();
    for map in [
        "map_new_from_linear_memory",
        "sparse_map_new_from_linear_memory",
    ] {
        let (mut layout, mut bodies) = plan();
        layout.helpers[2] = Helper::Typed(Call {
            op: Op::Pack(vec!["spender".into(), "owner".into()]),
            ..record("Order")
        });
        let mut pool = Pool::default();
        for (index, adapter) in bodies.iter_mut().take(3).enumerate() {
            let helper = layout.helpers[index].clone();
            let mut body = Body::new(&mut pool, &mut layout, &defs, 2);
            match helper {
                Helper::Vector(n) => body.new_vector(n),
                Helper::Typed(call) => body.adapter(&call),
                _ => unreachable!(),
            }
            *adapter = body.finish(2);
        }
        // The dense import may already have been redirected to sparse.
        assert_eq!(
            pool.hosts,
            ["vec_new_from_linear_memory", "map_new_from_linear_memory"]
        );
        pool.hosts[1] = map;
        let K(keys) = bodies[1].ops[6] else {
            unreachable!()
        };
        let start = pool.data.len().next_multiple_of(8);
        assert_eq!(
            reserve(
                &defs,
                &mut layout,
                &pool.hosts,
                &mut bodies,
                &[],
                start,
                512
            ),
            72
        );
        for (id, body) in bodies[..2].iter().enumerate() {
            let base = start + 24 * id;
            let at = base as u64;
            assert_eq!(slots(body), [at, at + 8, at + 16]);
            assert!(matches!(body.ops.as_slice(),
                [.., K(pos), K(n), I::Call(host), I::I64Store(_), I::End, P(0), I::I64Load(_)]
                    if *pos == u32val(base) && *n == u32val(2) && *host == id as u32));
        }
        assert!(matches!(bodies[1].ops.as_slice(),
            [.., K(table), K(_), K(_), I::Call(1), I::I64Store(_), I::End, P(0), I::I64Load(_)]
                if *table == keys));
        assert!(matches!(bodies[2].ops.as_slice(),
            [.., P(0), G(1), I::I64Store(_), P(8), G(0), I::I64Store(_), K(table), K(pos), K(_),
             I::Call(1), I::I64Store(_), I::End, P(0), I::I64Load(_)]
                if *table == keys && *pos == u32val(0)));
    }
}

#[test]
fn malformed_layouts_or_other_host_calls_keep_the_original_stores() {
    let helper = Helper::Typed(record("Offer"));
    let defs = registry();
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 2);
    body.adapter(&record("Offer"));
    let original = body.finish(2).ops;
    let mut valid = original.clone();
    reuse_pair(&helper, &pool.hosts, &mut valid, 128, 152);
    assert!(matches!(valid.as_slice(), [K(_),K(pos),K(_),I::Call(0)] if *pos == u32val(152)));
    let src = pool.scratch.start;
    pool.hosts.push("sparse_map_unpack_to_linear_memory");
    for (index, replacement) in [
        (0, P(1)),
        (0, P(120)),
        (1, G(1)),
        (
            2,
            I::I64Store(w::MemArg {
                offset: 8,
                align: 3,
                memory_index: 0,
            }),
        ),
        (3, P(src as i32)),
        (
            5,
            I::I64Store(w::MemArg {
                offset: 0,
                align: 3,
                memory_index: 1,
            }),
        ),
        (6, K(u32val(0) + 1)),
        (6, K(u32val(src + 8))),
        (6, K(u32val(120))),
        (7, K(u32val(src + 8))),
        (8, K(u32val(1))),
        (9, I::Call(1)),
    ] {
        let mut ops = original.clone();
        ops[index] = replacement;
        reuse_pair(&helper, &pool.hosts, &mut ops, 128, 152);
        assert_eq!(ops.len(), original.len(), "mutated op {index}");
    }
    for base in [src, 129] {
        let mut ops = original.clone();
        reuse_pair(&helper, &pool.hosts, &mut ops, 128, base);
        assert_eq!(ops.len(), original.len());
    }
}

#[test]
fn emitted_cache_reuses_only_the_last_full_pair_in_the_same_constructor() {
    for deferred in [false, true] {
        exercise_cache(deferred);
    }
}

fn exercise_cache(deferred: bool) {
    let (mut layout, mut bodies) = plan();
    if deferred {
        layout.page_views.insert(Ty::Named("Record".into()));
    }
    assert_eq!(
        reserve(&registry(), &mut layout, &[], &mut bodies, &[], 128, 512),
        if deferred { 48 } else { 72 }
    );
    assert_eq!(layout.key_globals, deferred);
    let mut globals = w::GlobalSection::new();
    if deferred {
        assert_eq!(layout.globals, [0, 0, 0]);
        assert!(slots(&bodies[0]).is_empty());
        remember_short(&mut bodies[0]);
        for &word in &layout.globals {
            globals.global(
                w::GlobalType {
                    val_type: I64,
                    mutable: true,
                    shared: false,
                },
                &w::ConstExpr::i64_const(word),
            );
        }
    }
    let mut types = w::TypeSection::new();
    types.ty().function([I64, I64], [I64]);
    let mut imports = w::ImportSection::new();
    imports.import("test", "construct", w::EntityType::Function(0));
    let mut functions = w::FunctionSection::new();
    let mut memory = w::MemorySection::new();
    memory.memory(w::MemoryType {
        minimum: 1,
        maximum: Some(1),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut exports = w::ExportSection::new();
    let mut code = w::CodeSection::new();
    for (id, name) in ["tag", "offer", "order"].into_iter().enumerate() {
        functions.function(0);
        exports.export(name, w::ExportKind::Func, id as u32 + 1);
        code.function(&bodies[id].finish(&layout, 0));
    }
    let mut wasm = w::Module::new();
    wasm.section(&types)
        .section(&imports)
        .section(&functions)
        .section(&memory)
        .section(&globals)
        .section(&exports)
        .section(&code);
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm.finish()[..]).unwrap();
    // Each construction produces a distinct object. A hit must return
    // the same handle without invoking the constructor again.
    type Inputs = Vec<(i64, i64)>;
    let mut linker = Linker::<Inputs>::new(&engine);
    linker
        .func_wrap(
            "test",
            "construct",
            |mut caller: Caller<'_, Inputs>, a: i64, b: i64| {
                caller.data_mut().push((a, b));
                ((caller.data().len() as i64) << 32) | 76
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Inputs::new());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let mut call = |name: &str, args| {
        instance
            .get_typed_func::<(i64, i64), i64>(&store, name)
            .unwrap()
            .call(&mut store, args)
            .unwrap()
    };
    let cold = call("tag", (0, 0));
    assert_ne!(cold, 0);
    assert_eq!(call("tag", (0, 0)), cold);
    let first = call("offer", (77, 77));
    let second = call("order", (77, 77));
    assert_ne!(first, second);
    assert_eq!(call("offer", (77, 77)), first);
    let high = i64::MIN | 77;
    let different_first = call("offer", (high, 77));
    assert_ne!(different_first, first);
    assert_eq!(call("offer", (high, 77)), different_first);
    assert_ne!(call("offer", (high, 76)), different_first);
    assert_ne!(call("offer", (77, 77)), first);
    assert_eq!(call("order", (77, 77)), second);
    assert_eq!(call("tag", (0, 0)), cold);
    assert_eq!(
        store.data(),
        &[(0, 0), (77, 77), (77, 77), (high, 77), (high, 76), (77, 77)]
    );
    // A different frame must never observe the first instance's handle.
    let other = linker.instantiate_and_start(&mut store, &module).unwrap();
    let second = other
        .get_typed_func::<(i64, i64), i64>(&store, "tag")
        .unwrap();
    assert_ne!(second.call(&mut store, (0, 0)).unwrap(), cold);
    let high_tag = second.call(&mut store, (high, 0)).unwrap();
    assert_eq!(second.call(&mut store, (high, 0)).unwrap(), high_tag);
    assert_ne!(second.call(&mut store, (high, high)).unwrap(), high_tag);
    assert_eq!(&store.data()[6..], &[(0, 0), (high, 0), (high, high)]);
}
