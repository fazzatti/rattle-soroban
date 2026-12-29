use super::*;
use crate::OptimizationGoal;
use stellar_xdr::{Int256Parts, UInt256Parts};
use wasmi::{Caller, Engine, Linker, Module, Store};

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,I256,U256};
#[contract] pub struct Integers;
#[contractimpl] impl Integers {
    pub fn signed(a: I256) -> Option<i128> { a.to_i128() }
    pub fn unsigned(a: U256) -> Option<u128> { a.to_u128() }
    pub fn pair(a: i128, b: u128) -> (u32, u32) { (a as u32, b as u32) }
}"#;

#[test]
fn wire_reader_is_private_to_the_canonical_encoding_in_each_profile() {
    let collectible = include_str!("../../../examples/collectible/collectible.rt");
    // The unbounded multiplier still needs the wide reader. A proven
    // u32 rate makes every wide host operand in this module unnecessary.
    let unbounded = collectible.replace("terms.1 as i128", "sale_price");
    for (fixture, source) in [
        SOURCE,
        include_str!("../parity/wide/contract.rt"),
        include_str!("../../../examples/vault/vault.rt"),
        collectible,
        &unbounded,
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = crate::soroban::build(source).unwrap();
        let code: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
        for mode in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
            p.defs.optimization = mode;
            let (wasm, layout) = encode(&p).unwrap();
            assert_eq!(
                layout.helpers.contains(&Helper::NumericRead),
                source != collectible,
                "wide codec fixture {fixture}"
            );
            if source == unbounded {
                assert!(layout
                    .helpers
                    .iter()
                    .any(|h| matches!(h, Helper::Buffer(Call{
                    op: Op::Storage(_,kind), ret: Ty::Tuple(_),..
                }) if kind=="get")));
            }
            if source == collectible {
                assert!(layout
                    .helpers
                    .iter()
                    .any(|h| matches!(h, Helper::Scale(_, 10000))));
            }
            lift::decode(&mut p, &wasm).unwrap();
            for (m, original) in p.methods.iter().zip(&code) {
                assert_eq!(&m.code, original, "{}", m.name);
            }
        }
    }
}

#[test]
fn only_rewrite_owned_accessors_with_disjoint_bounded_storage() {
    let p = crate::soroban::build(SOURCE).unwrap();
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut bodies = Vec::new();
    let mut spaces = linear::Space::plans(&p);
    let limit = 1024 - WIDE_BUFFER;
    for (t, part) in [
        (Ty::I256, 0),
        (Ty::I256, 1),
        (Ty::I256, 2),
        (Ty::I256, 3),
        (Ty::U128, 0),
        (Ty::U128, 1),
    ] {
        layout.intern(Helper::Word(t.clone(), part));
        let mut b = Body::new(&mut pool, &mut layout, &p.defs, 1);
        b.unpack_word(&t, part);
        bodies.push(b.finish(1));
    }
    assert!(!eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    layout.intern(Helper::Vector(2));
    let mut b = Body::new(&mut pool, &mut layout, &p.defs, 2);
    b.new_vector(2);
    bodies.push(b.finish(2));
    assert!(eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    assert!(!eligible(&p, &pool, &layout, &bodies, &spaces, limit + 1));
    spaces[0].observes_handles = true;
    assert!(!eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    spaces[0].observes_handles = false;
    bodies[6].dynamic.push(0);
    assert!(!eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    bodies[6].dynamic.clear();
    let forwarded = Helper::Buffer(Call {
        op: Op::FreshBytes,
        args: vec![Ty::Bytes],
        ret: Ty::Bytes,
    });
    layout.intern(forwarded);
    bodies.push(Adapter {
        ops: vec![I::LocalGet(0)],
        ..Adapter::default()
    });
    assert!(eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    bodies[7].ops.push(I::Drop);
    assert!(!eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    bodies[7].ops.pop();
    let pc = bodies[6].ops.len();
    bodies[6].checks.push((pc, 0));
    bodies[6].ops.push(I::Call(0));
    assert!(eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    bodies[6].checks.clear();
    assert!(!eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    bodies[6].ops.pop();
    layout.helpers[3] = Helper::Word(Ty::I256, 0);
    assert!(!eligible(&p, &pool, &layout, &bodies, &spaces, limit));
    bodies[3].ops.clear();
    assert!(!eligible(&p, &pool, &layout, &bodies, &spaces, limit));
}

const A: i64 = (1 << 32) | 71;
const B: i64 = (3 << 32) | 70;
const C: i64 = (5 << 32) | 71;
const D: i64 = (7 << 32) | 70;
const LOW: u64 = 0x0123_4567_89ab_cdef;

#[derive(Default)]
struct Trace {
    reads: Vec<i64>,
    bytes: Vec<u8>,
    packed: Vec<(i64, i64)>,
}

#[test]
fn native_xdr_preserves_signed_limbs_narrowing_and_two_full_cache_slots() {
    for mode in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let mut p = crate::soroban::build(SOURCE).unwrap();
        p.defs.optimization = mode;
        let (wasm, _) = encode(&p).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        linker
            .func_wrap("b", "_", |mut c: Caller<'_, Trace>, h: i64| {
                let value = match h {
                    A | C => ScVal::I256(Int256Parts {
                        hi_hi: if h == A { -1 } else { 0 },
                        hi_lo: u64::MAX,
                        lo_hi: 1 << 63,
                        lo_lo: LOW,
                    }),
                    B | D => ScVal::U256(UInt256Parts {
                        hi_hi: 0,
                        hi_lo: u64::from(h == D),
                        lo_hi: u64::MAX,
                        lo_lo: !LOW,
                    }),
                    _ => panic!("unexpected object"),
                };
                c.data_mut().reads.push(h);
                c.data_mut().bytes = value.to_xdr(Limits::none()).unwrap();
                (9i64 << 32) | 72
            })
            .unwrap();
        linker
            .func_wrap(
                "b",
                "1",
                |mut c: Caller<'_, Trace>, _h: i64, off: i64, pos: i64, n: i64| {
                    assert_eq!((off, pos, n), (u32val(4), u32val(8), u32val(32)));
                    let bytes = c.data().bytes.clone();
                    let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                    mem.write(&mut c, 8, &bytes[4..]).unwrap();
                    2i64
                },
            )
            .unwrap();
        for (name, tag) in [
            ("obj_from_i128_pieces", 69i64),
            ("obj_from_u128_pieces", 68i64),
        ] {
            let info = host::get(name).unwrap();
            linker
                .func_wrap(
                    info.1,
                    info.2,
                    move |mut c: Caller<'_, Trace>, hi: i64, lo: i64| {
                        c.data_mut().packed.push((hi, lo));
                        (11i64 << 32) | tag
                    },
                )
                .unwrap();
        }
        // The pair export forces a pre-existing bulk path. The probes
        // below deliberately never need to materialize this tuple.
        linker.func_wrap("v", "g", |_: i64, _: i64| 0i64).unwrap();
        linker.func_wrap("v", "_", || 0i64).unwrap();
        linker.func_wrap("v", "6", |_: i64, _: i64| 0i64).unwrap();
        let mut store = Store::new(&engine, Trace::default());
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let memory = vm.get_memory(&store, "memory").unwrap();
        let signed = vm.get_typed_func::<i64, i64>(&store, "signed").unwrap();
        let unsigned = vm.get_typed_func::<i64, i64>(&store, "unsigned").unwrap();
        for bad in [0, B, A | 0x100, 12] {
            assert!(signed.call(&mut store, bad).is_err());
        }
        assert_eq!(signed.call(&mut store, -256 | 13).unwrap(), -256 | 11);
        assert_eq!(unsigned.call(&mut store, 12).unwrap(), 10);
        assert_eq!(
            memory.data(&store).is_empty(),
            mode == OptimizationGoal::Memory
        );
        assert!(store.data().reads.is_empty());
        for _ in 0..2 {
            assert_eq!(signed.call(&mut store, A).unwrap(), (11 << 32) | 69);
            assert_eq!(unsigned.call(&mut store, B).unwrap(), (11 << 32) | 68);
        }
        assert_eq!(store.data().reads, [A, B]);
        assert_eq!(
            store.data().packed,
            [(i64::MIN, LOW as i64), (-1, !LOW as i64)].repeat(2)
        );
        assert_eq!(signed.call(&mut store, C).unwrap(), 2);
        assert_eq!(unsigned.call(&mut store, D).unwrap(), 2);
        signed.call(&mut store, A).unwrap();
        assert_eq!(store.data().reads, [A, B, C, D, A]);
        assert_eq!(memory.data(&store).len(), 65536);
    }
}
