use super::*;
use crate::OptimizationGoal;
use wasmi::{Engine, Linker, Module, Store};

const OWNER: i64 = 1 << 32 | 77;
const OTHER: i64 = 3 << 32 | 77;
const INPUT: i64 = 5 << 32 | 69;
const OUTPUT: i64 = 7 << 32 | 69;

fn small(n: i64) -> i64 {
    (n << 8) | 11
}

#[derive(Default)]
struct Trace {
    balance: Option<i64>,
    vectors: usize,
    events: usize,
    bytes: Vec<u8>,
    number: i128,
}

fn link(engine: &Engine, module: &Module) -> Linker<Trace> {
    let mut linker = Linker::<Trace>::new(engine);
    for import in module.imports() {
        let name = host::IMPORTS
            .iter()
            .find(|h| (h.1, h.2) == (import.module(), import.name()))
            .unwrap()
            .0;
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut c, args, out| {
                    let raw = |i: usize| args[i].i64().unwrap();
                    let num = |i| {
                        assert_eq!(raw(i) as u32, 4);
                        (raw(i) as u64 >> 32) as usize
                    };
                    let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                    let result = match name {
                        "vec_new_from_linear_memory" => {
                            let (start, count) = (num(0), num(1));
                            assert!(start + count * 8 <= mem.data(&c).len());
                            75
                        }
                        "vec_push_back" => {
                            c.data_mut().vectors += 1;
                            ((c.data().vectors as i64) << 32) | 75
                        }
                        "get_ledger_sequence" => u32val(1),
                        "require_auth" => 2,
                        "has_contract_data" => i64::from(c.data().balance.is_some()),
                        "get_contract_data" => c.data().balance.unwrap(),
                        "put_contract_data" => {
                            c.data_mut().balance = Some(raw(1));
                            2
                        }
                        "sparse_map_new_from_linear_memory" => {
                            assert_eq!(mem.data(&c).len(), 65536);
                            assert_eq!(num(2), 2);
                            76
                        }
                        "contract_event" => {
                            c.data_mut().events += 1;
                            2
                        }
                        "serialize_to_bytes" => {
                            assert_eq!(raw(0), INPUT);
                            let mut xdr = 10u32.to_be_bytes().to_vec();
                            xdr.extend(c.data().number.to_be_bytes());
                            c.data_mut().bytes = xdr;
                            72
                        }
                        "bytes_copy_to_linear_memory" => {
                            assert_eq!((raw(0), num(1), num(3)), (72, 4, 16));
                            let bytes = c.data().bytes.clone();
                            mem.write(&mut c, num(2), &bytes[4..]).unwrap();
                            2
                        }
                        "bytes_new_from_linear_memory" => {
                            let bytes = mem.data(&c)[num(0)..num(0) + num(1)].to_vec();
                            c.data_mut().bytes = bytes;
                            72
                        }
                        "deserialize_from_bytes" => {
                            assert_eq!(&c.data().bytes[..4], &10u32.to_be_bytes());
                            let n = i128::from_be_bytes(c.data().bytes[4..].try_into().unwrap());
                            c.data_mut().number = n;
                            OUTPUT
                        }
                        _ => panic!("unexpected call {name}"),
                    };
                    out[0] = wasmi::Val::I64(result);
                    Ok(())
                },
            )
            .unwrap();
    }
    linker
}

#[test]
fn immediate_paths_use_short_keys_until_a_transfer_publishes_its_map() {
    let mut p =
        crate::soroban::build(include_str!("../../../examples/credits/credits.rt")).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let original = p.methods.clone();
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert!(layout.page_views.is_empty());
    lift::decode(&mut p, &wasm).unwrap();
    for (m, before) in p.methods.iter().zip(original) {
        assert_eq!(m.code, before.code);
    }
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut store = Store::new(&engine, Trace::default());
    let vm = link(&engine, &module)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let mem = vm.get_memory(&store, "memory").unwrap();
    let balance = vm.get_typed_func::<i64, i64>(&store, "balance").unwrap();
    let allowance = vm
        .get_typed_func::<(i64, i64), i64>(&store, "allowance")
        .unwrap();
    let burn = vm
        .get_typed_func::<(i64, i64), i64>(&store, "burn")
        .unwrap();
    let transfer = vm
        .get_typed_func::<(i64, i64, i64), i64>(&store, "transfer")
        .unwrap();
    assert_eq!(
        allowance.call(&mut store, (OWNER, OTHER)).unwrap(),
        small(0)
    );
    store.data_mut().balance = Some(small(10));
    assert_eq!(balance.call(&mut store, OWNER).unwrap(), small(10));
    assert_eq!(burn.call(&mut store, (OWNER, small(2))).unwrap(), 2);
    assert_eq!(store.data().balance, Some(small(8)));
    assert!(store.data().vectors > 0);
    assert_eq!(store.data().events, 1);
    assert_eq!(
        transfer.call(&mut store, (OWNER, OTHER, small(9))).unwrap(),
        (2i64 << 32) | 3
    );
    assert_eq!(mem.data(&store).len(), 0);
    assert!(balance.call(&mut store, 4).is_err());
    assert_eq!(mem.data(&store).len(), 0);
    assert_eq!(
        transfer.call(&mut store, (OWNER, OWNER, small(3))).unwrap(),
        2
    );
    assert_eq!(store.data().balance, Some(small(8)));
    assert_eq!(store.data().events, 2);
    assert_eq!(mem.data(&store).len(), 65536);
    assert_eq!(balance.call(&mut store, OWNER).unwrap(), small(8));
}

#[test]
fn all_methods_can_start_cold_even_when_boxing_needs_a_page() {
    // Exercise the second codec pass in isolation. Automatic selection
    // additionally requires a complete group of imports worth sharing.
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub fn next(x:i128)->i128 { x + 1 }"#,
    )
    .unwrap();
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode_with(&p, Codec::Shared, BTreeSet::new()).unwrap();
    assert!(layout.helpers.contains(&Helper::Page));
    assert!(layout
        .sites
        .iter()
        .flatten()
        .all(|s| !matches!(s.action, Action::Initialize(_))));
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let linker = link(&engine, &module);
    // Either the reader or the writer can independently make the first
    // access. The write-only case crosses the largest small i128.
    for (input, n) in [
        (INPUT, 1i128 << 90),
        (small((1 << 55) - 1), (1i128 << 55) - 1),
    ] {
        let mut store = Store::new(
            &engine,
            Trace {
                number: n,
                ..Trace::default()
            },
        );
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let mem = vm.get_memory(&store, "memory").unwrap();
        let f = vm.get_typed_func::<i64, i64>(&store, "next").unwrap();
        assert_eq!(f.call(&mut store, small(1)).unwrap(), small(2));
        assert_eq!(mem.data(&store).len(), 0);
        assert_eq!(f.call(&mut store, input).unwrap(), OUTPUT);
        assert_eq!(store.data().number, n + 1);
        assert_eq!(mem.data(&store).len(), 65536);
        assert_eq!(f.call(&mut store, small(5)).unwrap(), small(6));
    }
}

#[test]
fn dynamic_offsets_and_observable_handles_stay_outside_the_shared_guard_plan() {
    let pool = Pool {
        shared_codec: true,
        ..Pool::default()
    };
    let mut layout = Layout::default();
    layout.intern(Helper::Word(Ty::I128, 0));
    let mut bodies = [Adapter {
        ops: vec![
            I::If(Block::Empty),
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
            I::End,
        ],
        ..Adapter::default()
    }];
    assert!(has_guard(&pool, &layout, &bodies));
    bodies[0].dynamic.push(1);
    assert!(!has_guard(&pool, &layout, &bodies));
    let p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn f(x:u32)->u32{x}",
    )
    .unwrap();
    let roots = [Dependencies::of(&p.methods[0], &[1], &[], false)];
    let mut spaces = linear::Space::plans(&p);
    assert!(select(&p, &pool, &layout, &bodies, &roots, 0, &spaces).is_none());
    bodies[0].dynamic.clear();
    assert!(select(&p, &pool, &layout, &bodies, &roots, 0, &spaces).is_some());
    spaces[0].observes_handles = true;
    assert!(select(&p, &pool, &layout, &bodies, &roots, 0, &spaces).is_none());
    spaces[0].observes_handles = false;
    bodies[0] = Adapter::default();
    assert!(select(&p, &pool, &layout, &bodies, &roots, 0, &spaces).is_some());
    layout.helpers[0] = Helper::Typed(Call {
        op: Op::ExplicitHost("bytes_new_from_linear_memory".into()),
        args: vec![Ty::U32, Ty::U32],
        ret: Ty::Bytes,
    });
    assert!(select(&p, &pool, &layout, &bodies, &roots, 0, &spaces).is_none());
}
