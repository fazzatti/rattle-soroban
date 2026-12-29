use super::*;
use crate::OptimizationGoal;
use stellar_xdr::{Int128Parts, Int256Parts, ReadXdr, UInt128Parts, UInt256Parts};
use wasmi::{Caller, Engine, Linker, Module, Store};

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Env,I256,U256,Symbol};
#[contract] pub struct Codec;
#[contractimpl] impl Codec {
    pub fn signed(a: I256) -> Option<i128> { a.to_i128() }
    pub fn unsigned(a: U256) -> Option<u128> { a.to_u128() }
    pub fn wider(e:Env, a:i128) -> I256 { I256::from_i128(&e, a) }
    pub fn wider_u(e:Env, a:u128) -> U256 { U256::from_u128(&e, a) }
    pub fn narrow(a:u128) -> i64 { a as i64 }
    pub fn pair(a: i128,b:u128) -> (u32,u32) { (a as u32, b as u32) }
    pub fn label(e:Env) -> Symbol { Symbol::new(&e, "A_longKey9") }
    pub fn other(e:Env) -> Symbol { Symbol::new(&e, "A_longKey9") }
}"#;

#[test]
fn checked_argument_rows_follow_the_relocated_numeric_caches() {
    let mut p = crate::soroban::build(include_str!("../../../examples/rwa/policy.rt")).unwrap();
    let original = p.methods.clone();
    for profile in [OptimizationGoal::Memory, OptimizationGoal::Cpu] {
        p.defs.optimization = profile;
        let (wasm, layout) = encode(&p).unwrap();
        assert!(layout.helpers.contains(&Helper::NumericRead));
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        for ty in [&Ty::U64, &Ty::I128] {
            let (pack, words) = accessors(ty).unwrap();
            for name in std::iter::once(pack).chain(words.iter().copied()) {
                let (_, ns, id, ..) = *host::get(name).unwrap();
                assert!(
                    !module.imports().any(|i| (i.module(), i.name()) == (ns, id)),
                    "{name}"
                );
            }
        }
        lift::decode(&mut p, &wasm).unwrap();
        for (m, old) in p.methods.iter().zip(&original) {
            assert_eq!(m.code, old.code);
        }
    }
}

#[derive(Default)]
struct Trace {
    bytes: Vec<u8>,
    objects: Vec<ScVal>,
    reads: Vec<i64>,
}

#[test]
fn boxed_writes_and_symbols_are_exact_and_preserve_cached_reads() {
    let low = 0x0123_4567_89ab_cdef_u64;
    let signed = ScVal::I128(Int128Parts {
        hi: i64::MIN,
        lo: low,
    });
    let unsigned = ScVal::U128(UInt128Parts {
        hi: u64::MAX,
        lo: !low,
    });
    let wide = ScVal::I256(Int256Parts {
        hi_hi: -1,
        hi_lo: u64::MAX,
        lo_hi: 1 << 63,
        lo_lo: low,
    });
    let wide_u = ScVal::U256(UInt256Parts {
        hi_hi: 0,
        hi_lo: 0,
        lo_hi: u64::MAX,
        lo_lo: !low,
    });
    let label = ScVal::Symbol("A_longKey9".try_into().unwrap());
    for goal in [OptimizationGoal::Memory, OptimizationGoal::Cpu] {
        let mut p = crate::soroban::build(SOURCE).unwrap();
        p.defs.optimization = goal;
        let original = p.methods.clone();
        let (wasm, _) = encode(&p).unwrap();
        lift::decode(&mut p, &wasm).unwrap();
        for (m, old) in p.methods.iter().zip(original) {
            assert_eq!(m.code, old.code);
        }
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        linker
            .func_wrap("b", "_", |mut c: Caller<'_, Trace>, handle: i64| {
                let v = c.data().objects[(handle >> 33) as usize].clone();
                c.data_mut().reads.push(handle);
                c.data_mut().bytes = v.to_xdr(Limits::none()).unwrap();
                (9i64 << 32) | 72
            })
            .unwrap();
        linker
            .func_wrap(
                "b",
                "1",
                |mut c: Caller<'_, Trace>, _h: i64, off: i64, pos: i64, n: i64| {
                    assert_eq!((off, pos), (u32val(4), u32val(FIRST + 8)));
                    let bytes = c.data().bytes.clone();
                    assert_eq!(n, u32val(bytes.len() - 4));
                    let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                    mem.write(&mut c, FIRST + 8, &bytes[4..]).unwrap();
                    2i64
                },
            )
            .unwrap();
        linker
            .func_wrap("b", "3", |mut c: Caller<'_, Trace>, pos: i64, n: i64| {
                let (off, len) = ((pos >> 32) as usize, (n >> 32) as usize);
                assert_eq!((pos, n), (u32val(off), u32val(len)));
                assert!(off + len <= FIRST || off >= WIDE_SHARED_BUFFER);
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                let bytes = mem.data(&c)[off..off + len].to_vec();
                c.data_mut().bytes = bytes;
                (11i64 << 32) | 72
            })
            .unwrap();
        linker
            .func_wrap("b", "0", |mut c: Caller<'_, Trace>, bytes: i64| {
                assert_eq!(bytes, (11i64 << 32) | 72);
                let v = ScVal::from_xdr(&c.data().bytes, Limits::none()).unwrap();
                let tag = match &v {
                    ScVal::I64(_) => 65,
                    ScVal::I128(_) => 69,
                    ScVal::U128(_) => 68,
                    ScVal::I256(_) => 71,
                    ScVal::U256(_) => 70,
                    ScVal::Symbol(_) => 74,
                    _ => panic!("unexpected value"),
                };
                c.data_mut().objects.push(v);
                ((c.data().objects.len() as i64 - 1) << 33) | tag
            })
            .unwrap();
        linker.func_wrap("v", "g", |_: i64, _: i64| 75i64).unwrap();
        linker.func_wrap("v", "_", || 75i64).unwrap();
        linker.func_wrap("v", "6", |_: i64, _: i64| 75i64).unwrap();
        let mut store = Store::new(&engine, Trace::default());
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let mem = vm.get_memory(&store, "memory").unwrap();
        let method = |n: &str| vm.get_typed_func::<i64, i64>(&store, n).unwrap();
        let narrow = method("narrow");
        let (a, b, c, d) = (
            method("wider"),
            method("wider_u"),
            method("signed"),
            method("unsigned"),
        );
        let name = vm.get_typed_func::<(), i64>(&store, "label").unwrap();
        let other = vm.get_typed_func::<(), i64>(&store, "other").unwrap();
        assert_eq!(a.call(&mut store, -256 | 11).unwrap(), -256 | 13);
        assert_eq!(d.call(&mut store, 12).unwrap(), 10);
        assert_eq!(narrow.call(&mut store, 10).unwrap(), 7);
        assert_eq!(
            mem.data(&store).is_empty(),
            goal == OptimizationGoal::Memory
        );
        store
            .data_mut()
            .objects
            .extend([signed.clone(), unsigned.clone()]);
        let x = a.call(&mut store, 69).unwrap();
        let y = b.call(&mut store, (1 << 33) | 68).unwrap();
        // Both cache entries remain valid after writing two 256-bit values
        // and decoding a long symbol from the immutable data area.
        let tag = name.call(&mut store, ()).unwrap();
        assert_eq!(other.call(&mut store, ()).unwrap(), tag);
        assert_eq!(name.call(&mut store, ()).unwrap(), tag);
        a.call(&mut store, 69).unwrap();
        b.call(&mut store, (1 << 33) | 68).unwrap();
        // The low limb of the cached U128 is a negative i64 outside
        // the immediate range. Its XDR must use the signed discriminant.
        let boxed = narrow.call(&mut store, (1 << 33) | 68).unwrap();
        assert_eq!(boxed as u32, 65);
        assert_eq!(
            store.data().objects[(boxed >> 33) as usize],
            ScVal::I64(!low as i64)
        );
        assert_eq!(store.data().reads, [69, (1 << 33) | 68]);
        c.call(&mut store, x).unwrap();
        d.call(&mut store, y).unwrap();
        assert_eq!(
            store.data().objects,
            [
                signed.clone(),
                unsigned.clone(),
                wide.clone(),
                wide_u.clone(),
                label.clone(),
                wide.clone(),
                wide_u.clone(),
                ScVal::I64(!low as i64),
                signed.clone(),
                unsigned.clone()
            ]
        );
    }
}

#[test]
#[should_panic(expected = "internal error: entered unreachable code")]
fn a_small_integer_cannot_be_encoded_as_a_boxed_scalar() {
    let plan = Writes {
        numbers: u8::MAX,
        ..Writes::default()
    };
    assert!(!plan.number(&Ty::I32));
    let mut pool = Pool {
        writes: plan,
        ..Pool::default()
    };
    let mut layout = Layout::default();
    let defs = Defs::default();
    // Bypass the selector to check the writer's internal invariant.
    Body::new(&mut pool, &mut layout, &defs, 1).write_number(&Ty::I32);
}

#[test]
fn invalid_or_dynamic_symbols_and_large_pools_keep_the_ordinary_import() {
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let defs = Defs::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 0);
    for bad in [b"".as_slice(), b"too_short", b"Too-long!!", &[b'a'; 33]] {
        assert!(!body.symbol_literal(bad));
    }
    assert!(body.symbol_literal(&[b'a'; 32]));
    for variant in [b"Bad-long!!".to_vec(), vec![b'L'; 33], vec![b'L'; 1100]] {
        // Model an unchecked internal data producer. Literal validation
        // normally rejects this input before adapter selection.
        let mut program = crate::soroban::build(SOURCE).unwrap();
        let mut changed = false;
        for step in program
            .methods
            .iter_mut()
            .find(|m| m.name == "label")
            .unwrap()
            .code
            .iter_mut()
        {
            if let Step::Call(Call {
                op: Op::Data(bytes),
                ret: Ty::Symbol,
                ..
            }) = step
            {
                bytes.clone_from(&variant);
                changed = true;
            }
        }
        assert!(changed);
        let fallback = encode_with(&program, Codec::SharedSymbols, BTreeSet::new())
            .unwrap()
            .0;
        assert_eq!(
            fallback,
            encode_with(&program, Codec::Shared, BTreeSet::new())
                .unwrap()
                .0
        );
        let (wasm, _) = encode(&program).unwrap();
        lift::decode(&mut program, &wasm).unwrap();
        let (_, ns, name, ..) = *host::get("symbol_new_from_linear_memory").unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        assert!(module
            .imports()
            .any(|i| (i.module(), i.name()) == (ns, name)));
    }
}

#[test]
fn direct_constructor_and_explicit_muxed_calls_pin_their_exact_imports() {
    let mut layout = Layout::default();
    let mut pool = Pool::default();
    let mut bodies = vec![];
    let defs = Defs::default();
    for t in &SCALARS[..3] {
        let helper = Helper::Pack(t.clone());
        let n = helper.argc() as u32;
        layout.intern(helper);
        let mut b = Body::new(&mut pool, &mut layout, &defs, n);
        b.pack_words(t);
        bodies.push(b.finish(n));
    }
    let full = Writes::plan(&pool, &layout, &bodies).unwrap();
    assert!(SCALARS[..3].iter().all(|t| full.number(t)));
    assert!(!full.number(&Ty::U64));
    layout.intern(Helper::Typed(Call {
        op: Op::Literal(i128::MAX.to_string()),
        args: vec![],
        ret: Ty::I128,
    }));
    let mut b = Body::new(&mut pool, &mut layout, &defs, 0);
    b.literal(&Ty::I128, &i128::MAX.to_string());
    bodies.push(b.finish(0));
    assert!(Writes::plan(&pool, &layout, &bodies).is_none());
    for (name, ret) in [
        ("get_address_from_muxed_address", Ty::Address),
        ("get_id_from_muxed_address", Ty::Option(Box::new(Ty::U64))),
    ] {
        let c = Call {
            op: Op::Host(name.into()),
            args: vec![Ty::MuxedAddress],
            ret,
        };
        layout.intern(Helper::Typed(c.clone()));
        let mut b = Body::new(&mut pool, &mut layout, &defs, 1);
        b.adapter(&c);
        bodies.push(b.finish(1));
    }
    let muxed = Writes::plan(&pool, &layout, &bodies).unwrap();
    assert!(muxed.muxed && !muxed.number(&Ty::I128));
    let Some(Helper::Typed(call)) = layout.helpers.last_mut() else {
        panic!()
    };
    call.op = Op::ExplicitHost("get_id_from_muxed_address".into());
    assert!(Writes::plan(&pool, &layout, &bodies).is_none());
}
