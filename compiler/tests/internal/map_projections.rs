use super::*;
use wasmi::{Caller, Engine, Linker, Module, Store};

struct Fixture {
    program: Program,
    layout: Layout,
    pool: Pool,
    bodies: Vec<Adapter>,
}

impl Fixture {
    fn new() -> Self {
        let mut defs = Defs::default();
        let name = Ty::Named("Row".into());
        let fields = [("z", Ty::U32), ("owner", Ty::Address), ("amount", Ty::I128)];
        defs.types.insert(
            "Row".into(),
            Data::Struct(
                fields
                    .iter()
                    .map(|(k, t)| (k.to_string(), t.clone()))
                    .collect(),
            ),
        );
        let pack = |order: [usize; 3]| Call {
            op: Op::Pack(order.iter().map(|&i| fields[i].0.into()).collect()),
            args: order.iter().map(|&i| fields[i].1.clone()).collect(),
            ret: name.clone(),
        };
        let read = |i: usize| Call {
            op: Op::Field(fields[i].0.into()),
            args: vec![name.clone()],
            ret: fields[i].1.clone(),
        };
        let mut layout = Layout::default();
        let mut pool = Pool::default();
        let mut bodies = Vec::new();
        for call in [pack([0, 1, 2]), pack([2, 0, 1]), read(0), read(1), read(2)] {
            let argc = call.args.len() as u32;
            layout.intern(Helper::Typed(call.clone()));
            let mut body = Body::new(&mut pool, &mut layout, &defs, argc);
            body.adapter(&call);
            bodies.push(body.finish(argc));
        }
        layout.intern(Helper::Typed(read(0)));
        assert_eq!(pool.hosts, ["map_new_from_linear_memory", "map_get"]);
        Self {
            program: Program {
                defs,
                methods: vec![],
            },
            layout,
            pool,
            bodies,
        }
    }

    fn apply(&mut self, total: usize, observers: bool) -> usize {
        let mut space = linear::Space::default();
        space.observes_handles = observers;
        let start = self.pool.data.len().next_multiple_of(8);
        super::super::optimize(
            &self.program,
            &mut self.layout,
            &mut self.pool,
            &mut self.bodies,
            &[space],
            start,
            total,
        )
    }
}

#[test]
fn only_complete_typed_bulk_maps_and_exact_projections_may_share_private_words() {
    let reject = |change: fn(&mut Fixture)| {
        let mut f = Fixture::new();
        f.layout.helpers[1] = Helper::Vector(3);
        change(&mut f);
        assert_eq!(f.apply(512, false), 0);
    };
    reject(|f| f.program.defs.types.clear());
    reject(|f| f.bodies[0].checks.push((0, 0)));
    reject(|f| f.bodies[0].dynamic.push(0));
    reject(|f| f.bodies[0].ops.clear());
    reject(|f| f.bodies[0].ops[1] = G(0)); // amount is argument two
    reject(|f| f.bodies[0].ops[9] = K(u32val(f.pool.scratch.start)));
    reject(|f| f.bodies[0].ops[10] = K(u32val(65536)));
    reject(|f| f.bodies[0].ops[11] = K(u32val(4)));
    reject(|f| f.pool.hosts[0] = "vec_new_from_linear_memory");
    reject(|f| f.pool.hosts[1] = "map_has");
    reject(|f| f.bodies[2].ops[1] = K(14));
    reject(|f| f.layout.uses[2] = 1);
    reject(|f| {
        let Helper::Typed(c) = &mut f.layout.helpers[2] else {
            panic!()
        };
        c.op = Op::Field("very_long_field".into());
    });
    reject(|f| {
        let Helper::Typed(c) = &mut f.layout.helpers[0] else {
            panic!()
        };
        c.args[0] = Ty::Option(Box::new(Ty::U32));
    });
    let mut f = Fixture::new();
    f.pool.hosts[0] = "sparse_map_new_from_linear_memory";
    assert_eq!(f.apply(512, true), 0);
    assert_eq!(f.apply(65536 - 63, false), 0);
    assert_eq!(f.apply(65536 - 64, false), 64);
}

fn module() -> Vec<u8> {
    let mut f = Fixture::new();
    assert_eq!(f.apply(512, false), 64);
    let mut types = w::TypeSection::new();
    types.ty().function([I64; 3], [I64]);
    types.ty().function([I64; 2], [I64]);
    types.ty().function([I64], [I64]);
    let mut imports = w::ImportSection::new();
    imports.import("test", "pack", w::EntityType::Function(0));
    imports.import("test", "get", w::EntityType::Function(1));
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
    exports.export("memory", w::ExportKind::Memory, 0);
    let mut code = w::CodeSection::new();
    for (i, name) in ["row", "reordered", "z", "owner", "amount"]
        .into_iter()
        .enumerate()
    {
        functions.function(if i < 2 { 0 } else { 2 });
        exports.export(name, w::ExportKind::Func, i as u32 + 2);
        code.function(&f.bodies[i].finish(&f.layout, 0));
    }
    let mut wasm = w::Module::new();
    wasm.section(&types)
        .section(&imports)
        .section(&functions)
        .section(&memory)
        .section(&exports)
        .section(&code);
    wasm.finish()
}

#[test]
fn forwarding_preserves_whole_maps_decoders_eviction_and_frame_isolation() {
    #[derive(Default)]
    struct Host {
        rows: Vec<[i64; 3]>,
        gets: usize,
    }
    let engine = Engine::default();
    let module = Module::new(&engine, &module()[..]).unwrap();
    let mut linker = Linker::<Host>::new(&engine);
    linker
        .func_wrap(
            "test",
            "pack",
            |mut c: Caller<'_, Host>, _keys: i64, ptr: i64, count: i64| {
                assert_eq!(count, u32val(3));
                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                let mut bytes = [0; 24];
                memory
                    .read(&c, (ptr as u64 >> 32) as usize, &mut bytes)
                    .unwrap();
                let row = std::array::from_fn(|i| {
                    i64::from_le_bytes(bytes[8 * i..][..8].try_into().unwrap())
                });
                c.data_mut().rows.push(row);
                ((c.data().rows.len() as i64) << 32) | 76
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "test",
            "get",
            |mut c: Caller<'_, Host>, handle: i64, key: i64| {
                c.data_mut().gets += 1;
                if handle == 0 {
                    return u32val(99);
                }
                let index = ["amount", "owner", "z"]
                    .iter()
                    .position(|s| {
                        soroban_env_common::Symbol::try_from_small_bytes(s.as_bytes())
                            .unwrap()
                            .to_val()
                            .get_payload() as i64
                            == key
                    })
                    .unwrap();
                c.data().rows[(handle as u64 >> 32) as usize - 1][index]
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Host::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let pack = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "row")
        .unwrap();
    let other = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "reordered")
        .unwrap();
    let z = instance.get_typed_func::<i64, i64>(&store, "z").unwrap();
    let owner = instance
        .get_typed_func::<i64, i64>(&store, "owner")
        .unwrap();
    let amount = instance
        .get_typed_func::<i64, i64>(&store, "amount")
        .unwrap();
    // Zero is a sentinel, never a hit, even in a fresh frame.
    assert_eq!(z.call(&mut store, 0).unwrap(), u32val(99));
    let address = (1_i64 << 32) | 77;
    let boxed = i64::MIN | 69;
    let a = pack.call(&mut store, (u32val(4), address, 11)).unwrap();
    let b = other.call(&mut store, (boxed, u32val(5), 77)).unwrap();
    assert_ne!(a, b);
    assert_eq!(
        store.data().rows,
        [[11, address, u32val(4)], [boxed, 77, u32val(5)]]
    );
    for (handle, expected) in [(a, 4), (b, 5)] {
        assert_eq!(z.call(&mut store, handle).unwrap(), u32val(expected));
    }
    assert_eq!(owner.call(&mut store, a).unwrap(), address);
    assert_eq!(amount.call(&mut store, b).unwrap(), boxed);
    assert_eq!(store.data().gets, 1);
    let bad = pack.call(&mut store, (u32val(4), u32val(77), 11)).unwrap();
    assert!(owner.call(&mut store, bad).is_err());
    assert_eq!(amount.call(&mut store, b).unwrap(), boxed);
    assert_eq!(store.data().gets, 1);
    assert_eq!(owner.call(&mut store, a).unwrap(), address);
    assert_eq!(store.data().gets, 2);
    let fresh = linker.instantiate_and_start(&mut store, &module).unwrap();
    let read = fresh.get_typed_func::<i64, i64>(&store, "amount").unwrap();
    assert_eq!(read.call(&mut store, b).unwrap(), boxed);
    assert_eq!(store.data().gets, 3);
}

#[test]
fn rwa_projections_omit_map_get_and_bind_both_handle_tests_to_replay() {
    use wasmparser::{Operator, Parser, Payload};
    let mut p = crate::soroban::build(include_str!("../../../examples/rwa/rwa.rt")).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let (mut bytes, layout) = encode(&p).unwrap();
    let mut retained = layout.retained.iter();
    let mut guards = Vec::new();
    let mut fields = BTreeSet::new();
    for item in Parser::new(0).parse_all(&bytes) {
        let body = match item.unwrap() {
            Payload::ImportSection(imports) => {
                for item in imports {
                    let import = item.unwrap();
                    assert_ne!((import.module, import.name), ("m", "1"));
                }
                continue;
            }
            Payload::CodeSectionEntry(body) => body,
            _ => continue,
        };
        let Some(&i) = retained.next() else { break };
        let Helper::Typed(Call {
            op: Op::Field(key),
            args,
            ..
        }) = &layout.helpers[i]
        else {
            continue;
        };
        if args != &[Ty::Named("AccountSnapshot".into())] {
            continue;
        }
        fields.insert(key.as_str());
        let mut calls = 0;
        for entry in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            match entry.unwrap() {
                (Operator::I64Eq, at) => guards.push(at),
                (Operator::Call { .. }, _) => calls += 1,
                _ => {}
            }
        }
        assert_eq!(calls, 0, "unnecessary fallback for {key}");
    }
    assert_eq!(fields, BTreeSet::from(["address", "balance", "frozen"]));
    assert_eq!(guards.len(), 6);
    lift::decode(&mut p, &bytes).unwrap();
    bytes[guards[1]] = 0x52; // i64.ne
    assert!(lift::decode(&mut p, &bytes).is_err());
}

#[test]
fn deferred_rwa_keys_share_the_last_pair_and_index_only_on_the_bulk_path() {
    use wasmparser::{Operator, Parser, Payload};
    let mut p = crate::soroban::build(include_str!("../../../examples/rwa/rwa.rt")).unwrap();
    p.defs.optimization = crate::OptimizationGoal::Memory;
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let (bytes, layout) = encode(&p).unwrap();
    assert!(layout.key_globals && layout.key_bulk.is_none());
    let index = layout
        .retained
        .iter()
        .position(|&i| layout.helpers[i] == Helper::Vector(2))
        .unwrap();
    let pair = Parser::new(0)
        .parse_all(&bytes)
        .filter_map(|part| match part.unwrap() {
            Payload::CodeSectionEntry(body) => Some(body),
            _ => None,
        })
        .nth(index)
        .unwrap();
    let mut globals = Vec::new();
    let mut switches = 0;
    let mut cold = false;
    let (mut loads, mut stores) = (Vec::new(), Vec::new());
    for op in pair.get_operators_reader().unwrap() {
        match op.unwrap() {
            Operator::MemorySize { .. } => switches += 1,
            Operator::GlobalSet { global_index } => globals.push(global_index),
            Operator::Else => cold = true,
            Operator::I64Store { memarg } => {
                assert!(switches == 1 && !cold);
                stores.push(memarg.offset);
            }
            Operator::I64Load { memarg } => {
                assert!(switches == 1 && !cold);
                loads.push(memarg.offset);
            }
            _ => {}
        }
    }
    assert!(cold);
    assert_eq!(switches, 1);
    // The first word is the empty-sentinel check on reads and
    // invalidation on replacement. Then both inputs, then the handle.
    assert_eq!(loads, [16, 0, 8, 16]);
    assert_eq!(stores, loads);
    assert_eq!(globals, [2, 0, 1]);
    lift::decode(&mut p, &bytes).unwrap();
}
