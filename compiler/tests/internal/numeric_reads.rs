use super::*;
use crate::OptimizationGoal;
use stellar_xdr::{Int128Parts, Limits, ScVal, UInt128Parts, WriteXdr};
use wasmi::{Caller, Engine, Linker, Module, Store};

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl};
#[contract] pub struct Words;
#[contractimpl] impl Words {
    pub fn left(a: i128) -> u32 { a as u32 }
    pub fn right(a: u128) -> u32 { a as u32 }
    pub fn before(a: i128, b: i128) -> bool { a < b }
    pub fn after(a: u128, b: u128) -> bool { a > b }
    pub fn pair(a: i64, b: u64) -> (u32, u32) { (a as u32, b as u32) }
}"#;

#[test]
fn the_trial_only_changes_memory_mode_and_retains_canonical_replay() {
    for source in [
        SOURCE,
        include_str!("../parity/arithmetic/contract.rt"),
        include_str!("../parity/amounts/contract.rt"),
        include_str!("../parity/limits/contract.rt"),
    ] {
        let mut p = crate::soroban::build(source).unwrap();
        let code: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
        let (ordinary, old) = encode(&p).unwrap();
        assert!(!old.helpers.contains(&Helper::NumericRead));
        p.defs.optimization = OptimizationGoal::Memory;
        let (wasm, new) = encode(&p).unwrap();
        assert!(new.helpers.contains(&Helper::NumericRead), "{source}");
        assert!(new.imports + 2 <= old.imports);
        assert!(lift::decode(&mut p, &ordinary).is_err());
        lift::decode(&mut p, &wasm).unwrap();
        for (m, original) in p.methods.iter().zip(code) {
            assert_eq!(m.code, original, "{}", m.name);
        }
    }
}

#[test]
fn require_distinct_owned_imports_and_a_closed_numeric_profile() {
    let mut p = crate::soroban::build(SOURCE).unwrap();
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut bodies = Vec::new();
    let limit = 1024 - READ_BUFFER;
    for (t, part) in [(Ty::U64, 0), (Ty::I64, 0), (Ty::U128, 0), (Ty::U128, 1)] {
        layout.intern(Helper::Word(t.clone(), part));
        let mut b = Body::new(&mut pool, &mut layout, &p.defs, 1);
        b.unpack_word(&t, part);
        bodies.push(b.finish(1));
    }
    assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    layout.intern(Helper::Vector(2));
    let mut b = Body::new(&mut pool, &mut layout, &p.defs, 2);
    b.new_vector(2);
    bodies.push(b.finish(2));
    assert!(eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit + 1, &[]));
    let mut space = linear::Space::default();
    space.observes_handles = true;
    assert!(!eligible(&p, &pool, &layout, &bodies, &[space], limit, &[]));
    let mut space = linear::Space::default();
    space.inputs.push(0);
    assert!(!eligible(&p, &pool, &layout, &bodies, &[space], limit, &[]));
    bodies[4].dynamic.push(0);
    assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    bodies[4].dynamic.clear();
    // The same numerical index of a private call must not count as
    // another direct host access, even if both have the same arity.
    let site = bodies[4].ops.len();
    bodies[4].checks.push((site, 0));
    bodies[4].ops.push(I::Call(0));
    assert!(eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    bodies[4].checks.clear();
    assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    bodies[4].ops.pop();
    for other in [
        Helper::ArrayInput,
        Helper::Word(Ty::I128, 1),
        Helper::Word(Ty::U128, 0),
    ] {
        layout.helpers[3] = other;
        assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    }
    layout.helpers[3] = Helper::Word(Ty::U128, 1);
    layout.helpers[4] = Helper::Word(Ty::U128, 0);
    bodies[4].ops = vec![I::Call(2)];
    bodies[3].ops.clear();
    assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    bodies[3].ops.push(I::Call(3));
    let cold = Step::If(vec![Step::Block(vec![Step::Get(0)])], vec![]);
    p.methods[0].code.push(cold);
    assert!(eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    for other in [
        Step::While(vec![], vec![]),
        Step::Bounded(vec![], vec![], 1),
        Step::Invoke("before".into()),
        Step::Call(Call {
            op: Op::Host("obj_to_u64".into()),
            args: vec![Ty::U64],
            ret: Ty::U64,
        }),
    ] {
        p.methods[0].code.push(other);
        assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
        p.methods[0].code.pop();
    }
    p.methods[0].locals.push(Ty::Val);
    assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    // Even a pool with both XDR imports cannot opt into reuse without
    // complete method-to-adapter and observation information.
    pool.hosts
        .extend(["serialize_to_bytes", "bytes_copy_to_linear_memory"]);
    assert!(!eligible(&p, &pool, &layout, &bodies, &[], limit, &[]));
    assert!(!eligible(&p, &pool, &layout, &bodies[..4], &[], limit, &[]));
}

fn mixed(extra: &str) -> String {
    SOURCE
        .replace(
            "use soroban_sdk::{contract, contractimpl};",
            "use soroban_sdk::{contract,contractimpl,Bytes,BytesN,Env,String,Val,xdr::ToXdr};",
        )
        .replace(
            "impl Words {",
            &format!(
                r#"impl Words {{
        pub fn serialize(e:Env, n:u32)->Bytes {{ n.to_xdr(&e) }}
        pub fn load(packet:BytesN<4>)->u32 {{ u32::from_le_bytes(packet.to_array()) }}
        pub fn label(e:Env)->String {{ String::from_str(&e,"data") }}
        pub fn observe(v:Val)->u64 {{ v.get_payload() }}
        {extra}
    "#
            ),
        )
}

fn imports(wasm: &[u8]) -> BTreeSet<(String, String)> {
    let module = Module::new(&Engine::default(), wasm).unwrap();
    module
        .imports()
        .map(|i| (i.module().into(), i.name().into()))
        .collect()
}

fn endpoint(id: &str) -> (String, String) {
    let (_, module, name, ..) = *host::get(id).unwrap();
    (module.into(), name.into())
}

#[test]
fn independent_codec_and_payload_methods_allow_six_reader_imports_to_disappear() {
    for source in [
        mixed(""),
        include_str!("../parity/xdrparts/contract.rt").into(),
    ] {
        let mut p = crate::soroban::build(&source).unwrap();
        frontend::constants::simplify(&mut p);
        forward_rows(&mut p);
        let original = p.methods.clone();
        let (direct, old) = encode(&p).unwrap();
        assert!(!old.helpers.contains(&Helper::NumericRead));
        p.defs.optimization = OptimizationGoal::Memory;
        let (wasm, new) = encode(&p).unwrap();
        assert!(new.helpers.contains(&Helper::NumericRead), "{source}");
        let before = imports(&direct);
        let after = imports(&wasm);
        for ty in [Ty::U64, Ty::I64, Ty::U128, Ty::I128] {
            for name in accessors(&ty).unwrap().1 {
                assert!(before.contains(&endpoint(name)), "{name}");
                assert!(!after.contains(&endpoint(name)), "{name}");
            }
        }
        for name in ["serialize_to_bytes", "bytes_copy_to_linear_memory"] {
            assert!(before.contains(&endpoint(name)) && after.contains(&endpoint(name)));
        }
        assert!(lift::decode(&mut p, &direct).is_err());
        lift::decode(&mut p, &wasm).unwrap();
        for (m, old) in p.methods.iter().zip(original) {
            assert_eq!(m.code, old.code, "{}", m.name);
        }
    }
}

#[test]
fn mixed_readers_reject_explicit_endpoints_and_escaping_reads() {
    for (source, retained) in [
        (
            mixed("pub fn raw(n:u64)->u64 { host::obj_to_u64(n) }"),
            "obj_to_u64",
        ),
        (
            mixed("pub fn raw(at:u32)->Bytes { host::bytes_new_from_linear_memory(at,4) }"),
            "bytes_new_from_linear_memory",
        ),
        (
            mixed("pub fn visible(v:Val,n:i128)->(u64,u32) { (v.get_payload(),n as u32) }"),
            "obj_to_i128_lo64",
        ),
        (
            mixed("pub fn visible(v:Val,n:i128)->(u64,u32) { (v.get_payload(),low(n)) }")
                + "\nfn low(n:i128)->u32 { n as u32 }",
            "obj_to_i128_lo64",
        ),
        (
            mixed("pub fn pack(e:Env,n:i128)->Bytes { (n as u32).to_xdr(&e) }"),
            "obj_to_i128_lo64",
        ),
        (
            mixed("").replace("n.to_xdr(&e)", "Bytes::new(&e)"),
            "obj_to_u64",
        ),
    ] {
        let mut p = crate::soroban::build(&source).unwrap();
        p.defs.optimization = OptimizationGoal::Memory;
        let (wasm, layout) = encode(&p).unwrap();
        assert!(!layout.helpers.contains(&Helper::NumericRead), "{source}");
        assert!(imports(&wasm).contains(&endpoint(retained)), "{source}");
        lift::decode(&mut p, &wasm).unwrap();
    }
}

const A: i64 = (1 << 32) | 69;
const B: i64 = (3 << 32) | 69;
const C: i64 = (5 << 32) | 68;
const D: i64 = (7 << 32) | 65;
const E: i64 = (9 << 32) | 64;
const BYTES: i64 = (11 << 32) | 72;

#[test]
fn mixed_memory_initializer_keeps_the_cache_data_and_codec_scratch_disjoint() {
    const PACKET: i64 = (13 << 32) | 72;
    let mut p = crate::soroban::build(&mixed("")).unwrap();
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert!(layout.helpers.contains(&Helper::NumericRead));
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("v", "g", |_: i64, _: i64| -> i64 { unreachable!() })
        .unwrap();
    linker
        .func_wrap("i", "_", |_: i64| -> i64 { unreachable!() })
        .unwrap();
    linker
        .func_wrap("b", "8", |h: i64| {
            assert_eq!(h, PACKET);
            u32val(4)
        })
        .unwrap();
    linker
        .func_wrap("b", "_", |mut c: Caller<'_, u32>, h: i64| {
            assert_eq!(h, A);
            *c.data_mut() += 1;
            BYTES
        })
        .unwrap();
    linker
        .func_wrap(
            "b",
            "1",
            |mut c: Caller<'_, u32>, h: i64, off: i64, pos: i64, n: i64| {
                let start = (pos as u64 >> 32) as usize;
                assert_eq!(pos as u32, 4);
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                if h == PACKET {
                    assert!(start >= READ_BUFFER);
                    assert_eq!((off, n), (u32val(0), u32val(4)));
                    mem.write(&mut c, start, &[5, 6, 7, 8]).unwrap();
                } else {
                    assert_eq!((h, off, pos, n), (BYTES, u32val(4), u32val(8), u32val(16)));
                    let xdr = ScVal::I128(Int128Parts {
                        hi: i64::MIN,
                        lo: 17,
                    })
                    .to_xdr(Limits::none())
                    .unwrap();
                    mem.write(&mut c, start, &xdr[4..]).unwrap();
                }
                2_i64
            },
        )
        .unwrap();
    linker
        .func_wrap("b", "i", |c: Caller<'_, u32>, pos: i64, n: i64| {
            let start = (pos as u64 >> 32) as usize;
            assert!(start >= READ_BUFFER);
            assert_eq!((pos as u32, n), (4, u32val(4)));
            let mem = c.get_export("memory").unwrap().into_memory().unwrap();
            let mut bytes = [0; 4];
            mem.read(&c, start, &mut bytes).unwrap();
            assert_eq!(&bytes, b"data");
            73_i64
        })
        .unwrap();
    let mut store = Store::new(&engine, 0_u32);
    let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
    let observe = vm.get_typed_func::<i64, i64>(&store, "observe").unwrap();
    let label = vm.get_typed_func::<(), i64>(&store, "label").unwrap();
    let left = vm.get_typed_func::<i64, i64>(&store, "left").unwrap();
    let load = vm.get_typed_func::<i64, i64>(&store, "load").unwrap();
    assert_eq!(observe.call(&mut store, PACKET).unwrap(), (PACKET << 8) | 6);
    assert!(vm
        .get_memory(&store, "memory")
        .unwrap()
        .data(&store)
        .is_empty());
    assert_eq!(left.call(&mut store, A).unwrap(), u32val(17));
    assert_eq!(load.call(&mut store, PACKET).unwrap(), u32val(0x0807_0605));
    assert_eq!(label.call(&mut store, ()).unwrap(), 73);
    assert_eq!(left.call(&mut store, A).unwrap(), u32val(17));
    assert_eq!(*store.data(), 1);
}

#[derive(Default)]
struct Trace {
    reads: Vec<i64>,
    bytes: Vec<u8>,
    pair: Vec<i64>,
}

#[test]
fn real_xdr_preserves_immediates_extremes_cache_eviction_and_tuple_scratch() {
    let mut p = crate::soroban::build(SOURCE).unwrap();
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, 3);
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("b", "_", |mut c: Caller<'_, Trace>, h: i64| {
            let value = match h {
                A | B => ScVal::I128(Int128Parts {
                    hi: i64::MIN,
                    lo: if h == A { 0 } else { 0x0123_4567_89ab_cdef },
                }),
                C => ScVal::U128(UInt128Parts {
                    hi: u64::MAX,
                    lo: u64::MAX,
                }),
                D => ScVal::I64(i64::MIN + 0x1234_5678),
                E => ScVal::U64(u64::MAX),
                _ => panic!("invalid numeric object {h}"),
            };
            c.data_mut().reads.push(h);
            c.data_mut().bytes = value.to_xdr(Limits::none()).unwrap();
            BYTES
        })
        .unwrap();
    linker
        .func_wrap(
            "b",
            "1",
            |mut c: Caller<'_, Trace>, h: i64, off: i64, pos: i64, n: i64| {
                assert_eq!((h, off, pos), (BYTES, u32val(4), u32val(8)));
                let data = c.data().bytes[4..].to_vec();
                assert_eq!(n, u32val(data.len()));
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                mem.write(&mut c, 8, &data).unwrap();
                2i64
            },
        )
        .unwrap();
    linker
        .func_wrap("v", "g", |mut c: Caller<'_, Trace>, pos: i64, n: i64| {
            assert_eq!(n, u32val(2));
            assert_eq!(pos as u32, 4);
            let start = (pos as u64 >> 32) as usize;
            assert!(start >= READ_BUFFER);
            let mem = c.get_export("memory").unwrap().into_memory().unwrap();
            let mut bytes = [0; 16];
            mem.read(&c, start, &mut bytes).unwrap();
            c.data_mut().pair = bytes
                .chunks_exact(8)
                .map(|b| i64::from_le_bytes(b.try_into().unwrap()))
                .collect();
            (13i64 << 32) | 75
        })
        .unwrap();
    let mut store = Store::new(&engine, Trace::default());
    let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
    let memory = vm.get_memory(&store, "memory").unwrap();
    let left = vm.get_typed_func::<i64, i64>(&store, "left").unwrap();
    let right = vm.get_typed_func::<i64, i64>(&store, "right").unwrap();
    let before = vm
        .get_typed_func::<(i64, i64), i64>(&store, "before")
        .unwrap();
    let after = vm
        .get_typed_func::<(i64, i64), i64>(&store, "after")
        .unwrap();
    let pair = vm
        .get_typed_func::<(i64, i64), i64>(&store, "pair")
        .unwrap();
    for bad in [0, C, A | 0x100, E] {
        assert!(left.call(&mut store, bad).is_err());
    }
    assert!(before.call(&mut store, (A, C)).is_err());
    assert_eq!(left.call(&mut store, i64::MIN | 11).unwrap(), u32val(0));
    assert_eq!(
        right.call(&mut store, -256 | 10).unwrap(),
        u32val(u32::MAX as usize)
    );
    assert!(memory.data(&store).is_empty());
    assert!(store.data().reads.is_empty());
    // Equal high words force a second comparison on the two low words.
    assert_eq!(before.call(&mut store, (A, B)).unwrap(), 1);
    assert_eq!(left.call(&mut store, B).unwrap(), u32val(0x89ab_cdef));
    assert_eq!(before.call(&mut store, (A, 11)).unwrap(), 1);
    assert_eq!(store.data().reads, [A, B]);
    assert_eq!(after.call(&mut store, (C, 10)).unwrap(), 1);
    assert_eq!(
        right.call(&mut store, C).unwrap(),
        u32val(u32::MAX as usize)
    );
    for _ in 0..2 {
        pair.call(&mut store, (D, E)).unwrap();
        assert_eq!(
            store.data().pair,
            [u32val(0x1234_5678), u32val(u32::MAX as usize)]
        );
    }
    assert_eq!(left.call(&mut store, A).unwrap(), u32val(0));
    assert_eq!(store.data().reads, [A, B, C, D, E, A]);
    assert_eq!(memory.data(&store).len(), 65536);
}
