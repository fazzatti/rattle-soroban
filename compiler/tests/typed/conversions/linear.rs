//! Check the emitted code using a deliberately small host. Opaque handles
//! must cross SDK calls as handles. Private fixed-array leaves may
//! receive descriptors only when every caller shares that convention.
use soroban_env_common::Tag;
use wasmi::{Caller, Engine, Linker, Module, Store};

#[path = "tuple_regression.rs"]
mod tuple_regression;

fn compile(source: &str) -> Vec<u8> {
    crate::compile_unverified(&crate::contract(source))
        .unwrap_or_else(|e| panic!("{source}\n{e}"))
        .wasm
}

fn encoded(n: u32) -> i64 {
    (i64::from(n) << 32) | Tag::U32Val as i64
}

fn index(n: i64) -> usize {
    assert_eq!(n as u32, Tag::U32Val as u32);
    (n as u64 >> 32) as usize
}

const VEC: i64 = (1 << 32) | Tag::VecObject as i64;
const BYTES: i64 = (1 << 32) | Tag::BytesObject as i64;

#[derive(Default)]
struct Scratch {
    expected: Vec<u8>,
    data: Vec<u8>,
    copies: usize,
    reads: usize,
    ledger_reads: usize,
}

impl Scratch {
    // Each invocation below constructs exactly one fresh host object.
    // Prescribe its complete byte representation before entering Wasm.
    fn begin(&mut self, expected: &[u8]) {
        self.expected = expected.to_vec();
        self.data.clear();
        self.copies = 0;
        self.reads = 0;
        self.ledger_reads = 0;
    }
}

fn capture(mut caller: Caller<'_, Scratch>, pos: i64, len: i64, stride: usize) -> i64 {
    let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
    assert!(caller.data().data.is_empty());
    assert_eq!(index(len) * stride, caller.data().expected.len());
    let mut data = vec![0; index(len) * stride];
    memory.read(&caller, index(pos), &mut data).unwrap();
    assert_eq!(data, caller.data().expected);
    caller.data_mut().data = data;
    if stride == 8 {
        VEC
    } else {
        BYTES
    }
}
fn restore(mut caller: Caller<'_, Scratch>, pos: i64, len: i64, stride: usize) -> i64 {
    let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
    let data = caller.data().data.clone();
    assert!(!data.is_empty());
    assert_eq!(caller.data().copies, 0);
    assert_eq!(data.len(), index(len) * stride);
    memory.write(&mut caller, index(pos), &data).unwrap();
    caller.data_mut().copies += 1;
    Tag::Void as i64
}

#[test]
fn private_array_helper_loads_one_copy_of_each_typed_vector() {
    // A second, SDK-facing caller prevents a private descriptor ABI for
    // this leaf. Both sites must still send genuine vectors to the callee.
    let source = r#"
    fn fold(a:[u32;4],n:u32)->u32 {
        let mut total=0u32;
        #[bounded(20)] for i in 0..n {
            total=total.wrapping_add(a[i as usize]);
            total=total.wrapping_add(1);
            total=total.wrapping_mul(3);
        }
        total
    }
    #[contract]pub fn run(n:u32)->u32{fold([4,1,3,7],n)}
    #[contract]pub fn mixed(items:Vec<u32>,n:u32)->u32{let _=items;fold([4,1,3,7],n)}
    "#;
    let wasm = compile(source);
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("v", "g", |c: Caller<'_, Scratch>, pos: i64, len: i64| {
            capture(c, pos, len, 8)
        })
        .unwrap();
    linker
        .func_wrap(
            "v",
            "h",
            |c: Caller<'_, Scratch>, handle: i64, pos: i64, len: i64| {
                assert_eq!(handle, VEC);
                restore(c, pos, len, 8)
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Scratch::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
    let input = [4u32, 1, 3, 7];
    let original: Vec<u8> = input
        .iter()
        .flat_map(|n| encoded(*n).to_le_bytes())
        .collect();
    for n in 0..=4 {
        store.data_mut().begin(&original);
        let expected = input[..n]
            .iter()
            .fold(0u32, |value, elt| (value + elt + 1) * 3);
        assert_eq!(
            run.call(&mut store, encoded(n as u32)).unwrap(),
            encoded(expected)
        );
        assert_eq!(store.data().data, original);
        assert_eq!(store.data().copies, 1);
    }
    store.data_mut().begin(&original);
    assert!(run.call(&mut store, encoded(5)).is_err());
    assert_eq!(store.data().copies, 1);
    store.data_mut().begin(&original);
    assert!(run.call(&mut store, encoded(2) ^ 1).is_err());
    assert!(store.data().data.is_empty());
    let mixed = instance
        .get_typed_func::<(i64, i64), i64>(&store, "mixed")
        .unwrap();
    assert_eq!(
        mixed.call(&mut store, (VEC, encoded(1))).unwrap(),
        encoded(15)
    );
    assert_eq!(store.data().copies, 1);
}

#[test]
fn a_real_sdk_conversion_still_sends_a_host_handle_and_preserves_host_failure() {
    for (helper, body) in [
        ("", "let row=[a,b];Vec::from_array(&e,row).get_unchecked(n)"),
        (
            "fn pick(e:Env,row:[u32;2],i:u32)->u32{Vec::from_array(&e,row).get_unchecked(i)}",
            "pick(e,[a,b],n)",
        ),
    ] {
        let bytes = compile(&format!(
            r#"
        {helper}
        #[contract]pub fn run(e:Env,a:u32,b:u32,n:u32)->u32{{ {body} }}
        "#
        ));
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut linker = Linker::new(&engine);
        linker
            .func_wrap("v", "g", |c: Caller<'_, Scratch>, pos: i64, len: i64| {
                capture(c, pos, len, 8)
            })
            .unwrap();
        linker
            .func_wrap(
                "v",
                "1",
                |mut c: Caller<'_, Scratch>, handle: i64, i: i64| -> Result<i64, wasmi::Error> {
                    assert_eq!(handle, VEC);
                    c.data_mut().reads += 1;
                    match index(i) {
                        0 => Ok(encoded(7)),
                        1 => Ok(encoded(2)),
                        _ => Err(wasmi::Error::new("checked host vector index")),
                    }
                },
            )
            .unwrap();
        let mut store = Store::new(&engine, Scratch::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = instance
            .get_typed_func::<(i64, i64, i64), i64>(&store, "run")
            .unwrap();
        let expected = [encoded(7), encoded(2)]
            .into_iter()
            .flat_map(i64::to_le_bytes)
            .collect::<Vec<_>>();
        for n in [0, 1, 2, u32::MAX] {
            store.data_mut().begin(&expected);
            let result = run.call(&mut store, (encoded(7), encoded(2), encoded(n)));
            assert_eq!(store.data().reads, 1);
            assert_eq!(store.data().data, expected);
            if n < 2 {
                assert_eq!(result.unwrap(), encoded(if n == 0 { 7 } else { 2 }));
            } else {
                assert!(result
                    .unwrap_err()
                    .to_string()
                    .contains("checked host vector index"));
            }
        }
    }
}

#[test]
fn private_generic_fixed_arrays_preserve_optional_words_and_avoid_host_construction() {
    let wasm = compile(
        r#"
    use core::num::NonZeroU32;
    fn select<T:Ord+Copy,const N:usize>(input:[T;N], n:u32)->T {
        let mut values=input; values.sort_unstable(); values[n as usize]
    }
    #[contract]pub fn run(a:u32,b:u32,n:u32)->u32 {
        let input=[a,b];
        let selected=select(input,n);
        selected ^ input[n as usize]
    }
    #[contract]pub fn optional(a:u32,b:u32,n:u32)->u32 {
        let values=[a,b].map(NonZeroU32::new);
        if values.iter().any(Option::is_none) {return 0;}
        select(values.map(Option::unwrap),n).get()
    }
    "#,
    );
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    assert_eq!(module.imports().count(), 0);
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "run")
        .unwrap();
    let optional = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "optional")
        .unwrap();
    for (a, b) in [(0, 0), (0, 7), (8, 0), (u32::MAX, 1), (2, 9), (23, 23)] {
        for i in [0, 1, 2, u32::MAX] {
            let args = (encoded(a), encoded(b), encoded(i));
            let first = run.call(&mut store, args);
            let second = optional.call(&mut store, args);
            if i < 2 {
                assert_eq!(first.unwrap(), encoded(if a > b { a ^ b } else { 0 }));
            } else {
                assert!(first.is_err());
            }
            if a == 0 || b == 0 {
                assert_eq!(second.unwrap(), encoded(0));
            } else if i < 2 {
                assert_eq!(
                    second.unwrap(),
                    encoded(if i == 0 { a.min(b) } else { a.max(b) })
                );
            } else {
                assert!(second.is_err());
            }
        }
    }
    assert!(optional
        .call(&mut store, (encoded(3) ^ 1, encoded(0), encoded(0)))
        .is_err());
}

#[test]
fn nested_and_byte_arrays_do_not_use_the_plain_word_unpacker() {
    for (args, body, input) in [
        ("[u8;4]", "a[i as usize] as u32", "[1u8,2,3,4]"),
        ("[[u32;2];4]", "a[i as usize][0]", "[[1u32,2];4]"),
        ("([u32;4],u32)", "a.0[i as usize]", "([1u32,2,3,4],7u32)"),
    ] {
        let wasm = compile(&format!(
            r#"
            fn fold(a:{args},n:u32)->u32{{
                let mut x=0u32;
                #[bounded(20)] for i in 0..n {{
                    x=x.wrapping_add({body});
                    x=x.wrapping_add(1);
                    x=x.wrapping_mul(3);
                }}
                x
            }}
            #[contract]pub fn run(n:u32)->u32{{fold({input},n)}}
        "#
        ));
        let module = Module::new(&Engine::default(), &wasm[..]).unwrap();
        assert!(module.imports().next().is_some(), "{args}");
        assert!(
            !module
                .imports()
                .any(|i| i.module() == "v" && i.name() == "h"),
            "{args}"
        );
    }
}

#[test]
fn mixed_host_calls_use_the_exact_narrow_load_width() {
    for (ty, size) in [("u8", 1usize), ("i16", 2), ("u32", 4)] {
        let wasm = compile(&format!(
            r#"
            #[contract]pub fn run(n:u32)->u32{{
                let b=(n as {ty}).to_le_bytes();
                let value={ty}::from_le_bytes(b);
                env::get_ledger_sequence().wrapping_add(value as u32)
            }}
        "#
        ));
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        linker
            .func_wrap("b", "3", |c: Caller<'_, Scratch>, pos: i64, len: i64| {
                capture(c, pos, len, 1)
            })
            .unwrap();
        linker
            .func_wrap(
                "b",
                "1",
                |c: Caller<'_, Scratch>, handle: i64, start: i64, pos: i64, len: i64| {
                    assert_eq!(handle, BYTES);
                    assert_eq!(index(start), 0);
                    restore(c, pos, len, 1)
                },
            )
            .unwrap();
        linker
            .func_wrap("x", "3", |mut c: Caller<'_, Scratch>| {
                assert_eq!(c.data().copies, 1);
                c.data_mut().ledger_reads += 1;
                encoded(7)
            })
            .unwrap();
        let mut store = Store::new(&engine, Scratch::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
        for n in [u32::MAX, 0, 1, 0x1234ff80, 0x56780001, 0x8000] {
            store.data_mut().begin(&n.to_le_bytes()[..size]);
            let value = match size {
                1 => u32::from(n as u8),
                2 => n as i16 as u32,
                _ => n,
            };
            assert_eq!(
                run.call(&mut store, encoded(n)).unwrap(),
                encoded(value.wrapping_add(7)),
                "{ty}"
            );
            assert_eq!(store.data().data, &n.to_le_bytes()[..size]);
            assert_eq!(store.data().copies, 1);
            assert_eq!(store.data().ledger_reads, 1);
        }
        store.data_mut().begin(&[]);
        assert!(run.call(&mut store, encoded(2) | 0x100).is_err());
        assert!(store.data().data.is_empty());
    }
}

#[test]
fn checked_results_and_local_buffer_edits_do_not_need_host_objects() {
    let wasm = compile(
        r#"
        extern crate alloc;
        use alloc::vec::Vec;
        fn fee(n:u32)->u32 {
            #[bounded(1)] loop { if n == 0 { break 2; } break 1; }
        }
        #[contract]pub fn run(n:u32)->Option<u32>{
            let byte=u8::try_from(n).ok()?;
            let mut buf=Vec::<u8>::new();
            buf.push(byte);
            let old=buf[0];
            buf[0]=old.wrapping_add(1);
            let updated=buf.as_slice();
            Some(fee(n) + u32::from(old) + u32::from(updated[0]))
        }
    "#,
    );
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
    for n in [0u32, 1, 254, 255, 256, u32::MAX] {
        let expected = if n > 255 {
            Tag::Void as i64
        } else {
            encoded(n + u32::from((n as u8).wrapping_add(1)) + if n == 0 { 2 } else { 1 })
        };
        assert_eq!(run.call(&mut store, encoded(n)).unwrap(), expected);
    }
    assert!(run.call(&mut store, encoded(1) ^ 1).is_err());
}

#[test]
fn sdk_calls_force_checked_results_back_to_real_vector_handles() {
    let wasm = compile(
        r#"
        #[contract]pub fn run(n:u32)->Option<u32>{
            let converted=u8::try_from(n).ok()?;
            Some(u32::from(converted)+env::get_ledger_sequence())
        }
    "#,
    );
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("v", "g", |c: Caller<'_, Scratch>, pos: i64, len: i64| {
            capture(c, pos, len, 8)
        })
        .unwrap();
    linker
        .func_wrap(
            "v",
            "1",
            |mut c: Caller<'_, Scratch>, handle: i64, position: i64| {
                assert_eq!(handle, VEC);
                let slot = index(position);
                assert!(slot < 2);
                let data = &c.data().data;
                let value = i64::from_le_bytes(data[slot * 8..slot * 8 + 8].try_into().unwrap());
                if slot == 1 {
                    assert_eq!(data[0], 1);
                }
                c.data_mut().copies += 1;
                value
            },
        )
        .unwrap();
    linker
        .func_wrap("x", "3", |mut c: Caller<'_, Scratch>| {
            c.data_mut().ledger_reads += 1;
            encoded(7)
        })
        .unwrap();
    let mut store = Store::new(&engine, Scratch::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
    for n in [0u32, 1, 255, 256, u32::MAX] {
        let fits = n <= 255;
        let void = Tag::Void as i64;
        let payload = if fits { encoded(n) } else { void };
        let expected: Vec<u8> = [i64::from(fits), payload]
            .into_iter()
            .flat_map(i64::to_le_bytes)
            .collect();
        store.data_mut().begin(&expected);
        let result = if fits { encoded(n + 7) } else { void };
        assert_eq!(run.call(&mut store, encoded(n)).unwrap(), result);
        assert_eq!(store.data().copies, 1 + usize::from(fits));
        assert_eq!(store.data().ledger_reads, usize::from(fits));
    }
    store.data_mut().begin(&[]);
    assert!(run.call(&mut store, encoded(1) ^ 1).is_err());
    assert!(store.data().data.is_empty());
}
