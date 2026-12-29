//! Exercise the actual four-limb kernel, cached XDR readers, high multiply
//! and signed packer. The only host imports are the four XDR operations.
use super::*;
use adapters::u32val;
use ethnum::I256;
use stellar_xdr::{Int256Parts, Limits, ReadXdr, ScVal, WriteXdr};
use wasmi::{Caller, Engine, Linker, Module, Store};

fn writer() -> xdr::Writes {
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let defs = Defs::default();
    let mut bodies = vec![];
    for t in [Ty::I256, Ty::U128, Ty::I128] {
        let helper = Helper::Pack(t.clone());
        let argc = helper.argc() as u32;
        layout.intern(helper);
        let mut body = Body::new(&mut pool, &mut layout, &defs, argc);
        body.pack_words(&t);
        bodies.push(body.finish(argc));
    }
    let writes = xdr::Writes::plan(&pool, &layout, &bodies).unwrap();
    assert!(writes.number(&Ty::I256));
    writes
}

fn wasm(fast_path: bool) -> Vec<u8> {
    let mut pool = Pool {
        wide_reads: true,
        numeric_reads: true,
        writes: writer(),
        ..Pool::default()
    };
    let mut layout = Layout::default();
    let defs = Defs::default();
    layout.intern(Helper::BoundedProduct(Call {
        op: Op::Arithmetic("*".into()),
        args: vec![Ty::I256; 2],
        ret: Ty::I256,
    }));
    layout.direct.insert(0);
    let mut bodies = vec![];
    while let Some(helper) = layout.helpers.get(bodies.len()).cloned() {
        let argc = helper.argc() as u32;
        let mut body = Body::new(&mut pool, &mut layout, &defs, argc);
        match helper {
            Helper::BoundedProduct(_) => {
                if fast_path {
                    body.wide_immediate("*", &Ty::I256, true);
                }
                body.bounded_i256_product();
            }
            Helper::Pack(t) => body.pack_words(&t),
            Helper::Word(t, part) => body.unpack_word(&t, part),
            Helper::NumericRead => body.numeric_read(),
            Helper::MulHigh => {
                let high = body.split_product(0, 1);
                body.ops(&[G(high)]);
            }
            _ => panic!("unexpected bounded product dependency"),
        }
        bodies.push(body.finish(argc));
    }
    assert_eq!(pool.hosts.len(), 4);
    assert!(!layout.helpers.contains(&Helper::Word(Ty::I256, 2)));
    let high = layout
        .helpers
        .iter()
        .position(|h| *h == Helper::MulHigh)
        .unwrap();
    assert_eq!(layout.uses[high], 4);
    layout.imports = pool.hosts.len() as u32;
    let code = layout.compact(&bodies, xdr::WIDE_SHARED_BUFFER).unwrap();
    let Binding::Call(target) = layout.bindings[0] else {
        panic!("kernel needs its own zeroed frame")
    };
    let mut types = w::TypeSection::new();
    for n in 0..=4 {
        types.ty().function(vec![I64; n], [I64]);
    }
    let mut imports = w::ImportSection::new();
    for name in pool.hosts {
        let (_, ns, id, args, _) = *host::get(name).unwrap();
        imports.import(ns, id, w::EntityType::Function(args.len() as u32));
    }
    let mut functions = w::FunctionSection::new();
    for id in layout.retained {
        functions.function(layout.helpers[id].argc() as u32);
    }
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
    exports.export("product", w::ExportKind::Func, target);
    let mut module = w::Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&memory)
        .section(&exports)
        .section(&code);
    module.finish()
}

#[derive(Default)]
struct Host {
    objects: Vec<I256>,
    bytes: Vec<u8>,
    reads: usize,
    writes: usize,
}

fn immediate(value: I256) -> bool {
    let end = I256::ONE << 55u32;
    (-end..end).contains(&value)
}

impl Host {
    fn encode(&mut self, value: I256) -> i64 {
        if immediate(value) {
            (value.as_i64() << 8) | 13
        } else {
            let id = self.objects.len() as i64;
            self.objects.push(value);
            (id << 33) | 71
        }
    }

    fn decode(&self, word: i64) -> I256 {
        if word & 255 == 13 {
            I256::from(word >> 8)
        } else {
            assert_eq!(word as u32, 71);
            self.objects[(word as u64 >> 33) as usize]
        }
    }
}

fn linker(engine: &Engine) -> Linker<Host> {
    let mut link = Linker::<Host>::new(engine);
    link.func_wrap("b", "_", |mut c: Caller<'_, Host>, word: i64| {
        assert_eq!(word as u32, 71);
        let (hi, lo) = c.data().decode(word).into_words();
        c.data_mut().reads += 1;
        c.data_mut().bytes = ScVal::I256(Int256Parts {
            hi_hi: (hi >> 64) as i64,
            hi_lo: hi as u64,
            lo_hi: (lo >> 64) as u64,
            lo_lo: lo as u64,
        })
        .to_xdr(Limits::none())
        .unwrap();
        72i64
    })
    .unwrap();
    link.func_wrap(
        "b",
        "1",
        |mut c: Caller<'_, Host>, b: i64, off: i64, at: i64, n: i64| {
            assert_eq!((b, off, at, n), (72, u32val(4), u32val(72), u32val(32)));
            let memory = c.get_export("memory").unwrap().into_memory().unwrap();
            let bytes = c.data().bytes.clone();
            memory.write(&mut c, 72, &bytes[4..]).unwrap();
            2i64
        },
    )
    .unwrap();
    link.func_wrap("b", "3", |mut c: Caller<'_, Host>, at: i64, n: i64| {
        assert_eq!((at, n), (u32val(0), u32val(36)));
        let mut bytes = vec![0; 36];
        c.get_export("memory")
            .unwrap()
            .into_memory()
            .unwrap()
            .read(&c, 0, &mut bytes)
            .unwrap();
        c.data_mut().bytes = bytes;
        72i64
    })
    .unwrap();
    link.func_wrap("b", "0", |mut c: Caller<'_, Host>, b: i64| {
        assert_eq!(b, 72);
        let ScVal::I256(p) = ScVal::from_xdr(&c.data().bytes, Limits::none()).unwrap() else {
            panic!("wrong XDR type")
        };
        let value = I256::from_words(
            (i128::from(p.hi_hi) << 64) | i128::from(p.hi_lo),
            (i128::from(p.lo_hi) << 64) | i128::from(p.lo_lo),
        );
        assert!(!immediate(value));
        c.data_mut().writes += 1;
        c.data_mut().encode(value)
    })
    .unwrap();
    link
}

#[test]
fn all_signs_carries_endpoints_and_immediate_results_match_the_signed_product() {
    let engine = Engine::default();
    let linker = linker(&engine);
    let limit = I256::ONE << 127u32;
    let mut edges = vec![
        I256::ZERO,
        I256::ONE,
        -I256::ONE,
        limit,
        -limit,
        limit - I256::ONE,
        -limit + I256::ONE,
    ];
    for bit in [31u32, 32, 55, 63, 64, 96, 126] {
        let p = I256::ONE << bit;
        for n in [p - I256::ONE, p, p + I256::ONE] {
            edges.extend([n, -n]);
        }
    }
    for fast in [false, true] {
        let module = Module::new(&engine, &wasm(fast)[..]).unwrap();
        let mut store = Store::new(&engine, Host::default());
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let product = vm
            .get_typed_func::<(i64, i64), i64>(&store, "product")
            .unwrap();
        // Wrong tags and nonzero reserved bits must trap before the
        // serializer can be called, even with a zero multiplier.
        for bad in [11, 70, 71 | 256] {
            assert!(product.call(&mut store, (bad, 13)).is_err());
            assert!(product.call(&mut store, (13, bad)).is_err());
        }
        assert_eq!((store.data().reads, store.data().writes), (0, 0));
        let mut verify = |x: I256, y: I256| {
            let expected = x.checked_mul(y).unwrap();
            let a = store.data_mut().encode(x);
            let b = store.data_mut().encode(y);
            let reads = store.data().reads;
            let writes = store.data().writes;
            let result = product.call(&mut store, (a, b)).unwrap();
            assert_eq!(store.data().decode(result), expected, "{x} * {y}");
            assert_eq!(
                store.data().reads - reads,
                usize::from(!immediate(x)) + usize::from(!immediate(y))
            );
            assert_eq!(
                store.data().writes - writes,
                usize::from(!immediate(expected))
            );
        };
        for &x in &edges {
            for &y in &edges {
                verify(x, y);
            }
        }
        // Reproducible asymmetric products with every input limb populated.
        let mut state = 0x9e3779b97f4a7c15u128;
        let mut next = || {
            state = state
                .wrapping_mul(0x2360ed051fc65da44385df649fccf645)
                .wrapping_add(1);
            I256::from(state as i128)
        };
        for _ in 0..256 {
            verify(next(), next());
        }
    }
}
