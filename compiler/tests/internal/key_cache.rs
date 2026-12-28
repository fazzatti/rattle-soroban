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
        assert_eq!(reserve(&defs, &layout, &mut bodies, &[], 128, 512), 0);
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
        assert_eq!(reserve(&defs, &layout, &mut bodies, &[], 128, 512), 0);
    }
    defs.storage.insert("Offer".into(), original);
    assert_eq!(reserve(&defs, &layout, &mut bodies, &[], 128, 512), 48);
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
        assert_eq!(reserve(&defs, &layout, &mut adapters, &[], 64, 256), 48);
        assert!(slots(&adapters[1]).is_empty());
        assert_eq!(slots(&adapters[2]), [88, 96, 104]);
    }
    layout.helpers[1] = Helper::Typed(record("Offer"));
    defs.types.insert(
        "Offer".into(),
        Data::TupleStruct(vec![("0".into(), Ty::Address), ("1".into(), Ty::Address)]),
    );
    defs.types.remove("Order");
    assert_eq!(reserve(&defs, &layout, &mut bodies, &[], 64, 256), 24);
    assert!(bodies[1..].iter().all(|body| slots(body).is_empty()));
}

#[test]
fn reservations_skip_observers_relocations_and_partial_slots() {
    let defs = registry();
    let (layout, mut bodies) = plan();
    let mut spaces = [linear::Space::default(), linear::Space::default()];
    spaces[1].observes_handles = true;
    assert_eq!(reserve(&defs, &layout, &mut bodies, &spaces, 128, 512), 0);
    spaces[1].observes_handles = false;
    bodies[0].checks.push((2, 1));
    bodies[1].dynamic.push(0);
    assert_eq!(reserve(&defs, &layout, &mut bodies, &spaces, 128, 512), 24);
    assert!(slots(&bodies[0]).is_empty() && slots(&bodies[1]).is_empty());
    assert_eq!(slots(&bodies[2]), [128, 136, 144]);
    for free in [0, 23, 24, 47, 48, 72] {
        let (_, mut bodies) = plan();
        let used = reserve(&defs, &layout, &mut bodies, &[], 128, 65536 - free);
        assert_eq!(used, free / 24 * 24);
        for (i, body) in bodies.iter().enumerate() {
            assert_eq!(!slots(body).is_empty(), i * 24 < used);
        }
    }
}

#[test]
fn emitted_cache_reuses_only_the_last_full_pair_in_the_same_constructor() {
    let (layout, mut bodies) = plan();
    assert_eq!(
        reserve(&registry(), &layout, &mut bodies, &[], 128, 512),
        72
    );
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
}
