use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Instance, Linker, Module, Store};

fn program(methods: &str) -> Program {
    let mut p = crate::soroban::build(&format!(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl,Bytes,Vec,Val}};
        #[contract] pub struct Endpoints;
        #[contractimpl] impl Endpoints {{ {methods} }}
    "
    ))
    .unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn imports(bytes: &[u8], name: &str) -> bool {
    let (_, namespace, field, ..) = *host::get(name).unwrap();
    let module = Module::new(&Engine::default(), bytes).unwrap();
    module
        .imports()
        .any(|i| (i.module(), i.name()) == (namespace, field))
}

fn emitted(methods: &str) -> Vec<u8> {
    emitted_for(methods, OptimizationGoal::Cpu)
}

fn emitted_for(methods: &str, goal: OptimizationGoal) -> Vec<u8> {
    let mut p = program(methods);
    p.defs.optimization = goal;
    let before = p.methods.clone();
    let (wasm, _) = encode(&p).unwrap();
    lift::decode(&mut p, &wasm).unwrap();
    for (method, original) in p.methods.iter().zip(before) {
        assert_eq!(method.code, original.code);
    }
    wasm
}

#[derive(Default)]
struct Page {
    size: usize,
    value: Option<i64>,
    calls: Vec<(i64, Option<i64>)>,
    vectors: Vec<Vec<i64>>,
    endpoints: Vec<(&'static str, i64)>,
    edits: Vec<(i64, i64, Option<i64>)>,
}

// Reserve relative handles 0 and 1 for a virtual input and a distinct
// empty input. Fallible reads may allocate real private result pairs.
const EMPTY: i64 = (1 << 33) | 75;

impl Page {
    fn put(&mut self, values: Vec<i64>) -> i64 {
        let handle = ((2 + self.vectors.len() as i64) << 33) | 75;
        self.vectors.push(values);
        handle
    }

    fn vector(&self, object: i64) -> Option<&[i64]> {
        let id = ((object as u64 >> 33) as usize).checked_sub(2)?;
        assert_eq!(object as u32, 75);
        Some(&self.vectors[id])
    }

    fn size(&self, object: i64) -> usize {
        if object == EMPTY {
            0
        } else {
            self.size
        }
    }
}

// A virtual collection of arbitrary length whose elements equal their
// indices. Monitor the actual ABI, including the read skipped on empty.
fn instance(wasm: &[u8]) -> (Store<Page>, Instance) {
    let engine = Engine::default();
    let module = Module::new(&engine, wasm).unwrap();
    let mut linker = Linker::new(&engine);
    let (_, ns, field, ..) = *host::get("vec_new").unwrap();
    linker
        .func_wrap(ns, field, |mut c: Caller<'_, Page>| {
            c.data_mut().put(vec![])
        })
        .unwrap();
    let (_, ns, field, ..) = *host::get("vec_new_from_linear_memory").unwrap();
    linker
        .func_wrap(
            ns,
            field,
            |mut c: Caller<'_, Page>, start: i64, len: i64| {
                assert_eq!((start as u32, len as u32), (4, 4));
                let at = (start as u64 >> 32) as usize;
                let n = (len as u64 >> 32) as usize;
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                let values = mem.data(&c)[at..at + 8 * n]
                    .chunks_exact(8)
                    .map(|raw| i64::from_le_bytes(raw.try_into().unwrap()))
                    .collect();
                c.data_mut().put(values)
            },
        )
        .unwrap();
    let (_, ns, field, ..) = *host::get("vec_push_back").unwrap();
    linker
        .func_wrap(ns, field, |mut c: Caller<'_, Page>, v: i64, item: i64| {
            let mut values = c.data().vector(v).unwrap().to_vec();
            values.push(item);
            c.data_mut().put(values)
        })
        .unwrap();
    for name in ["vec_front", "vec_back"] {
        let (_, ns, field, ..) = *host::get(name).unwrap();
        linker
            .func_wrap(ns, field, move |mut c: Caller<'_, Page>, object: i64| {
                let page = c.data_mut();
                page.endpoints.push((name, object));
                if page.size(object) == 0 {
                    return Err(wasmi::Error::new("Object/IndexBounds"));
                }
                Ok(page.value.unwrap())
            })
            .unwrap();
    }
    for (tag, size, get) in [(75, "vec_len", "vec_get"), (72, "bytes_len", "bytes_get")] {
        let (_, ns, field, ..) = *host::get(size).unwrap();
        linker
            .func_wrap(
                ns,
                field,
                move |mut caller: Caller<'_, Page>, object: i64| {
                    assert_eq!(object & 255, tag);
                    let page = caller.data_mut();
                    if let Some(values) = page.vector(object) {
                        return u32val(values.len());
                    }
                    page.calls.push((object, None));
                    u32val(page.size(object))
                },
            )
            .unwrap();
        let (_, ns, field, ..) = *host::get(get).unwrap();
        linker
            .func_wrap(
                ns,
                field,
                move |mut caller: Caller<'_, Page>, object: i64, index: i64| {
                    assert_eq!(object & 255, tag);
                    assert_eq!(index as u32, 4);
                    let page = caller.data_mut();
                    let offset = (index as u64 >> 32) as usize;
                    if let Some(values) = page.vector(object) {
                        return Ok(values[offset]);
                    }
                    page.calls.push((object, Some(index)));
                    if offset >= page.size(object) {
                        return Err(wasmi::Error::new("Object/IndexBounds"));
                    }
                    Ok(page.value.unwrap_or(index))
                },
            )
            .unwrap();
    }
    for name in ["bytes_del", "vec_del"] {
        let (_, ns, field, ..) = *host::get(name).unwrap();
        linker
            .func_wrap(
                ns,
                field,
                |mut caller: Caller<'_, Page>, object: i64, index: i64| {
                    assert_eq!(index as u32, 4);
                    let page = caller.data_mut();
                    page.edits.push((object, index, None));
                    if (index as u64 >> 32) as usize >= page.size(object) {
                        return Err(wasmi::Error::new("Object/IndexBounds"));
                    }
                    Ok(object + (2_i64 << 32))
                },
            )
            .unwrap();
    }
    let (_, ns, field, ..) = *host::get("vec_insert").unwrap();
    linker
        .func_wrap(
            ns,
            field,
            |mut caller: Caller<'_, Page>, object: i64, index: i64, value: i64| {
                caller.data_mut().edits.push((object, index, Some(value)));
                object + (2_i64 << 32)
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Page::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    (store, instance)
}

const BOTH: &str = r"
    pub fn head(v:Vec<u32>)->Option<u32>{v.first()}
    pub fn tail(v:Vec<u32>)->Option<u32>{v.last()}
    pub fn at(v:Vec<u32>,i:u32)->Option<u32>{v.get(i)}
    pub fn byte_head(b:Bytes)->u32{b.first().unwrap_or(255u8) as u32}
    pub fn byte_tail(b:Bytes)->u32{b.last().unwrap_or(255u8) as u32}
    pub fn byte_at(b:Bytes,i:u32)->u32{b.get(i).unwrap_or(255u8) as u32}
";

#[test]
fn shared_getters_preserve_bounds_tags_receiver_identity_and_lazy_checks() {
    let wasm = emitted(BOTH);
    for name in ["vec_front", "vec_back", "bytes_front", "bytes_back"] {
        assert!(!imports(&wasm, name));
    }
    let (mut store, guest) = instance(&wasm);
    for (name, tag, back) in [
        ("head", 75, false),
        ("tail", 75, true),
        ("byte_head", 72, false),
        ("byte_tail", 72, true),
    ] {
        let call = guest.get_typed_func::<i64, i64>(&store, name).unwrap();
        let arg = 3i64 << 32 | tag;
        for size in [0, 1, 17, 255, u32::MAX as usize] {
            store.data_mut().size = size;
            let index = u32val(if back { size.saturating_sub(1) } else { 0 });
            // Even a long Bytes object still holds octets.
            store.data_mut().value = (tag == 72).then(|| u32val(231));
            let mut calls = vec![(arg, None)];
            let expected = if size == 0 {
                if tag == 72 {
                    u32val(255)
                } else {
                    2
                }
            } else {
                calls.push((arg, Some(index)));
                store.data().value.unwrap_or(index)
            };
            assert_eq!(call.call(&mut store, arg).unwrap(), expected);
            assert_eq!(std::mem::take(&mut store.data_mut().calls), calls);
        }
        if tag == 75 {
            store.data_mut().value = Some(1); // Bool is not a u32.
            assert!(call.call(&mut store, arg).is_err());
            store.data_mut().calls.clear();
        }
    }
}

#[test]
fn changing_last_to_penultimate_is_detected_by_execution_and_replay() {
    let methods = "pub fn tail(v:Vec<u32>)->Option<u32>{v.last()}
        pub fn at(v:Vec<u32>,i:u32)->Option<u32>{v.get(i)}";
    let mut wasm = emitted(methods);
    // i64.const 1<<32 ; i64.sub. Keep the encoding width and types intact.
    let needle = [0x42, 0x80, 0x80, 0x80, 0x80, 0x10, 0x7d];
    let at = wasm
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    wasm[at + 5] = 0x20;
    let (mut store, guest) = instance(&wasm);
    store.data_mut().size = 3;
    let tail = guest.get_typed_func::<i64, i64>(&store, "tail").unwrap();
    assert_eq!(tail.call(&mut store, 75).unwrap(), u32val(1));
    assert!(lift::decode(&mut program(methods), &wasm).is_err());
}

#[test]
fn the_physical_getter_still_proves_the_logical_first_postcondition() {
    let source = r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract, contractimpl, Vec};
        #[contract] pub struct Reads;
        #[contractimpl] impl Reads {
            pub fn head(v:Vec<u32>)->Option<u32>
                reads { } ensures { result == v.get(0) } { v.first() }
            pub fn at(v:Vec<u32>,i:u32)->Option<u32>
                reads { } { v.get(i) }
        }";
    let good = crate::compile(source, true).unwrap();
    assert!(!imports(&good.wasm, "vec_front"));
    good.checks
        .unwrap()
        .verify_wasm(&good.wasm, None, None)
        .unwrap();
    let bad = crate::compile(&source.replace("==", "!="), true).unwrap();
    assert_eq!(bad.wasm, good.wasm);
    assert!(bad
        .checks
        .unwrap()
        .verify_wasm(&bad.wasm, None, None)
        .is_err());
}

#[test]
fn unchecked_sdk_and_raw_reads_keep_their_host_index_errors_in_both_profiles() {
    for (name, prefix, sdk, raw) in [
        (
            "vec_get",
            "let a=[x,7][1]; let v=Vec::from_array(&e,[x,a]);",
            "v.get_unchecked(n)",
            "host::vec_get(v,n)",
        ),
        (
            "bytes_get",
            "let a=x.to_be_bytes(); let v=Bytes::from_slice(&e,&a);",
            "v.get_unchecked(n) as u32",
            "host::bytes_get(v,n)",
        ),
    ] {
        for read in [sdk, raw] {
            let source = format!("pub fn item(e:Env,x:u32,n:u32)->u32{{{prefix}{read}}}");
            for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
                let mut p = program(&source);
                p.defs.optimization = goal;
                let original = p.methods[0].code.clone();
                let (wasm, _) = encode(&p).unwrap();
                assert!(imports(&wasm, name), "{source}");
                lift::decode(&mut p, &wasm).unwrap();
                assert_eq!(p.methods[0].code, original);
            }
        }
    }
}

#[test]
fn direct_sdk_endpoints_keep_empty_traps_and_explicit_imports() {
    let methods = "pub fn head(v:Vec<u32>)->u32{v.first_unchecked()}
        pub fn tail(v:Vec<u32>)->u32{v.last_unchecked()}
        pub fn at(v:Vec<u32>,i:u32)->Option<u32>{v.get(i)}
        pub fn byte(v:Bytes)->u32{v.first_unchecked() as u32}
        pub fn end(v:Bytes)->u32{v.last_unchecked() as u32}
        pub fn get(v:Bytes,i:u32)->u32{v.get(i).unwrap_or(0) as u32}";
    let wasm = emitted(methods);
    for name in ["vec_front", "vec_back", "bytes_front", "bytes_back"] {
        assert!(!imports(&wasm, name), "{name}");
    }
    let (mut store, guest) = instance(&wasm);
    for (name, arg, last) in [
        ("head", 75, false),
        ("tail", 75, true),
        ("byte", 72, false),
        ("end", 72, true),
    ] {
        let call = guest.get_typed_func::<i64, i64>(&store, name).unwrap();
        for size in [0, 1, 9, u32::MAX as usize] {
            store.data_mut().size = size;
            store.data_mut().value = Some(u32val(253));
            let out = call.call(&mut store, arg);
            if size == 0 {
                assert!(out.unwrap_err().to_string().contains("IndexBounds"));
            } else {
                assert_eq!(out.unwrap(), u32val(253));
            }
            let mut reads = vec![];
            if last {
                reads.push((arg, None));
            }
            let index = if last {
                (size as u32).wrapping_sub(1)
            } else {
                0
            };
            reads.push((arg, Some(u32val(index as usize))));
            assert_eq!(std::mem::take(&mut store.data_mut().calls), reads);
        }
    }
    for (op, ty) in [
        ("bytes_front", "Bytes"),
        ("bytes_back", "Bytes"),
        ("vec_front", "Vec<u32>"),
        ("vec_back", "Vec<u32>"),
    ] {
        let pinned = emitted(&format!(
            "{methods} pub fn raw(v:{ty})->u32{{host::{op}(v)}}"
        ));
        assert!(imports(&pinned, op));
    }
}

const FALLIBLE: &str = r"
    pub fn head(v:Vec<u32>)->Option<u32>{v.try_first().unwrap_or(Some(93))}
    pub fn tail(v:Vec<u32>)->Option<u32>{v.try_last().unwrap_or(Some(93))}
    pub fn first(v:Vec<u32>)->u32{v.try_first_unchecked().unwrap_or(93)}
    pub fn last(v:Vec<u32>)->u32{v.try_last_unchecked().unwrap_or(93)}
    pub fn raw_head(v:Vec<Val>)->Val{v.first_unchecked()}
    pub fn raw_tail(v:Vec<Val>)->Val{v.try_last_unchecked().unwrap()}
    pub fn present(v:Vec<Val>)->bool{v.try_last().unwrap().is_some()}
    pub fn marker(v:Vec<()>)->bool{v.try_first().is_err()}
    pub fn get(v:Vec<u32>,i:u32)->Option<u32>{v.get(i)}
";

#[test]
fn shared_fallible_endpoints_preserve_empty_conversion_failure_and_void_payloads() {
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let wasm = emitted_for(FALLIBLE, goal);
        assert!(imports(&wasm, "vec_get"));
        assert!(imports(&wasm, "vec_len"));
        assert!(!imports(&wasm, "vec_front"));
        assert!(!imports(&wasm, "vec_back"));
        let (mut store, guest) = instance(&wasm);
        for (name, checked, last) in [
            ("head", true, false),
            ("tail", true, true),
            ("first", false, false),
            ("last", false, true),
            ("raw_head", false, false),
            ("raw_tail", false, true),
            ("present", true, true),
            ("marker", true, false),
        ] {
            let call = guest.get_typed_func::<i64, i64>(&store, name).unwrap();
            for size in [0, 1, 17, u32::MAX as usize] {
                for value in [u32val(39), 1, 2] {
                    store.data_mut().size = size;
                    store.data_mut().value = Some(value);
                    let result = call.call(&mut store, 75);
                    let mut calls = vec![];
                    if checked {
                        calls.push((75, None));
                    }
                    if checked && size == 0 {
                        // Ok(None) is neither a conversion error nor Some(Void).
                        let absent = if matches!(name, "present" | "marker") {
                            0
                        } else {
                            2
                        };
                        assert_eq!(result.unwrap(), absent, "{name}");
                    } else {
                        let index = if last {
                            calls.push((75, None));
                            (size as u32).wrapping_sub(1)
                        } else {
                            0
                        };
                        calls.push((75, Some(u32val(index as usize))));
                        if size == 0 {
                            assert!(result
                                .unwrap_err()
                                .to_string()
                                .contains("Object/IndexBounds"));
                        } else {
                            let expected = match name {
                                "present" => 1,
                                "marker" => i64::from(value != 2),
                                "raw_head" | "raw_tail" => value,
                                _ if value as u32 == 4 => value,
                                _ => u32val(93),
                            };
                            assert_eq!(result.unwrap(), expected, "{name} {size} {value}");
                        }
                    }
                    assert_eq!(std::mem::take(&mut store.data_mut().calls), calls, "{name}");
                }
            }
        }
    }
}

#[test]
fn a_guard_on_another_receiver_never_suppresses_an_unchecked_read() {
    let methods = r"
        pub fn read(a:Vec<u32>,b:Vec<u32>)->bool{
            if 0 < a.len() {
                a.try_first_unchecked().is_ok() && b.try_first_unchecked().is_ok()
            } else {
                b.try_last_unchecked().is_ok()
            }
        }
        pub fn get(v:Vec<u32>,i:u32)->Option<u32>{v.get(i)}
    ";
    let wasm = emitted(methods);
    assert!(!imports(&wasm, "vec_front"));
    assert!(!imports(&wasm, "vec_back"));
    let (mut store, guest) = instance(&wasm);
    let read = guest
        .get_typed_func::<(i64, i64), i64>(&store, "read")
        .unwrap();
    store.data_mut().size = 7;
    let get = |v, n| (v, Some(u32val(n)));
    for (args, expected) in [
        ((75, EMPTY), vec![(75, None), get(75, 0), get(EMPTY, 0)]),
        (
            (EMPTY, EMPTY),
            vec![(EMPTY, None), (EMPTY, None), get(EMPTY, u32::MAX as usize)],
        ),
    ] {
        let error = read.call(&mut store, args).unwrap_err();
        assert!(error.to_string().contains("Object/IndexBounds"));
        assert_eq!(std::mem::take(&mut store.data_mut().calls), expected);
    }
    assert_eq!(read.call(&mut store, (EMPTY, 75)).unwrap(), 1);
    assert_eq!(
        std::mem::take(&mut store.data_mut().calls),
        [(EMPTY, None), (75, None), get(75, 6)]
    );
    // The first failed conversion must also preserve short-circuiting.
    store.data_mut().value = Some(1);
    assert_eq!(read.call(&mut store, (75, EMPTY)).unwrap(), 0);
    assert_eq!(store.data().calls, [(75, None), get(75, 0)]);
}

#[test]
fn exact_host_endpoints_pin_only_the_named_import_and_their_abi() {
    for (op, other) in [("vec_front", "vec_back"), ("vec_back", "vec_front")] {
        for ty in ["u32", "Val"] {
            let methods = format!("{FALLIBLE} pub fn explicit(v:Vec<{ty}>)->{ty}{{host::{op}(v)}}");
            let wasm = emitted(&methods);
            assert!(imports(&wasm, op));
            assert!(imports(&wasm, "vec_get"));
            assert!(!imports(&wasm, other));
            let (mut store, guest) = instance(&wasm);
            let raw = guest
                .get_typed_func::<i64, i64>(&store, "explicit")
                .unwrap();
            let value = if ty == "Val" { 2 } else { u32val(21) };
            store.data_mut().size = 5;
            store.data_mut().value = Some(value);
            assert_eq!(raw.call(&mut store, 75).unwrap(), value);
            let error = raw.call(&mut store, EMPTY).unwrap_err();
            assert!(error.to_string().contains("Object/IndexBounds"));
            assert_eq!(store.data().endpoints, [(op, 75), (op, EMPTY)]);
            assert!(store.data().calls.is_empty());
        }
    }
    let alone = emitted("pub fn first(v:Vec<u32>)->Option<u32>{v.first()}");
    assert!(imports(&alone, "vec_front"));
    assert!(!imports(&alone, "vec_get"));
}

#[test]
fn an_unchecked_first_needs_no_length_but_last_still_does() {
    let wasm = emitted(
        "pub fn head(v:Vec<Val>)->Val{v.first_unchecked()}
        pub fn tail(v:Vec<Val>)->Val{v.last_unchecked()}
        pub fn get(v:Vec<Val>,i:u32)->Val{v.get_unchecked(i)}",
    );
    assert!(!imports(&wasm, "vec_front"));
    assert!(imports(&wasm, "vec_get"));
    assert!(!imports(&wasm, "vec_len"));
    assert!(imports(&wasm, "vec_back"));
}

#[test]
fn an_indexed_endpoint_requires_a_matching_sdk_receiver() {
    let body = Adapter {
        ops: vec![G(0), I::Call(1)],
        ..Adapter::default()
    };
    for ty in [Ty::U32, Ty::Bytes, Ty::Vec(Box::new(Ty::U32))] {
        let expected = matches!(ty, Ty::Vec(_));
        let helper = Helper::Typed(Call {
            op: Op::Host("vec_front".into()),
            args: vec![ty],
            ret: Ty::U32,
        });
        assert_eq!(eligible(&helper, &body, 1, "vec_front", None), expected);
    }
}

#[test]
fn local_option_payloads_keep_their_helper_and_scratch_relocations() {
    let methods = "pub fn present(v:Vec<Val>)->bool{v.last().is_some()}
        pub fn value(v:Vec<u32>,i:u32)->Option<u32>{v.get(i)}";
    assert!(!imports(&emitted(methods), "vec_back"));
    let helper = Helper::Typed(Call {
        op: Op::Optional(Optional::Lookup("vec_back".into(), Ty::Val)),
        args: vec![Ty::Vec(Box::new(Ty::Val))],
        ret: Ty::Val.optional(),
    });
    let mut body = Adapter {
        ops: vec![
            G(0),
            I::Call(0),
            K(4),
            I::I64Ne,
            I::If(Block::Result(I64)),
            G(0),
            I::Call(1),
            I::Call(1),
            K(0),
        ],
        checks: vec![(7, 1)],
        dynamic: vec![8],
        ..Adapter::default()
    };
    assert!(eligible(&helper, &body, 6, "vec_back", Some(0)));
    assert!(!eligible(&helper, &body, 6, "vec_back", Some(1)));
    for receiver in [Ty::U32, Ty::Bytes, Ty::Vec(Box::new(Ty::U32))] {
        let wrong = Helper::Typed(Call {
            op: Op::Optional(Optional::Lookup("vec_back".into(), Ty::Val)),
            args: vec![receiver],
            ret: Ty::Val.optional(),
        });
        assert!(!eligible(&wrong, &body, 6, "vec_back", Some(0)));
    }
    body.checks.insert(0, (1, 0));
    assert!(!eligible(&helper, &body, 6, "vec_back", Some(0)));
    body.checks.remove(0);
    body.dynamic.insert(0, 2);
    assert!(!eligible(&helper, &body, 6, "vec_back", Some(0)));
    body.dynamic.remove(0);
    index(&mut body, 6, Some(0));
    assert_eq!(body.checks, [(11, 1)]);
    assert_eq!(body.dynamic, [12]);
    assert!(matches!(body.ops[11], I::Call(1)));
    assert!(matches!(body.ops[12], K(0)));
}

#[test]
fn shared_deletions_keep_original_receivers_bounds_and_indices() {
    let methods = "
        pub fn first(v: Vec<u32>) -> Vec<u32> { let mut a=v; let _=a.pop_front(); a }
        pub fn last(v: Vec<u32>) -> Vec<u32> { let mut a=v; let _=a.pop_back(); a }
        pub fn take(v: Vec<u32>) -> Vec<u32> { let mut a=v; let _=a.pop_back_unchecked(); a }
        pub fn read(v: Vec<u32>, i:u32)->Option<u32> { v.get(i) }
        pub fn cut(v: Vec<u32>, i:u32)->Vec<u32> { let mut a=v; a.remove_unchecked(i); a }
        pub fn trim(b: Bytes)->Bytes { let mut a=b; let _=a.pop_back(); a }
        pub fn peek(b: Bytes,i:u32)->u32 { b.get_unchecked(i) as u32 }
        pub fn drop_at(b: Bytes,i:u32)->Bytes { let mut a=b; a.remove_unchecked(i); a }
        pub fn prepend(v:Vec<u32>,n:u32)->Vec<u32> { let mut a=v; a.push_front(n); a }
        pub fn put(v:Vec<u32>,i:u32,n:u32)->Vec<u32> { let mut a=v; a.insert(i,n); a }";
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let wasm = emitted_for(methods, goal);
        for op in [
            "vec_pop_back",
            "vec_pop_front",
            "bytes_pop",
            "vec_push_front",
        ] {
            assert!(!imports(&wasm, op), "{op}");
        }
        let (mut store, instance) = instance(&wasm);
        store.data_mut().value = Some(u32val(17));
        for (name, tag, front) in [
            ("first", 75, true),
            ("last", 75, false),
            ("take", 75, false),
            ("trim", 72, false),
        ] {
            let arg = (3_i64 << 32) | tag;
            let call = instance.get_typed_func::<i64, i64>(&store, name).unwrap();
            for size in [0, 1, 9, u32::MAX as usize] {
                store.data_mut().size = size;
                store.data_mut().edits.clear();
                let result = call.call(&mut store, arg);
                if size == 0 {
                    if name == "take" {
                        assert!(result
                            .unwrap_err()
                            .to_string()
                            .contains("Object/IndexBounds"));
                    } else {
                        assert_eq!(result.unwrap(), arg);
                    }
                    assert!(store.data().edits.is_empty());
                } else {
                    assert_eq!(result.unwrap(), arg + (2_i64 << 32));
                    let at = if front { 0 } else { size - 1 };
                    assert_eq!(store.data().edits, [(arg, u32val(at), None)]);
                }
            }
        }
        let prepend = instance
            .get_typed_func::<(i64, i64), i64>(&store, "prepend")
            .unwrap();
        store.data_mut().edits.clear();
        assert_eq!(prepend.call(&mut store, (75, u32val(31))).unwrap(), EMPTY);
        assert_eq!(store.data().edits, [(75, u32val(0), Some(u32val(31)))]);
    }
}

#[test]
fn explicit_edits_keep_the_requested_import_even_with_indexed_removal() {
    let raw = emitted(
        "
        pub fn del(v:Vec<Val>, i:u32)->Vec<Val>{host::vec_del(v,i)}
        pub fn len(v:Vec<Val>)->u32{v.len()}
        pub fn pop(v:Vec<Val>)->Vec<Val>{host::vec_pop_back(v)}
        pub fn pop_first(v:Vec<Val>)->Vec<Val>{host::vec_pop_front(v)}
        pub fn cut(b:Bytes, i:u32)->Bytes{host::bytes_del(b,i)}
        pub fn size(b:Bytes)->u32{b.len()}
        pub fn remove(b:Bytes)->Bytes{host::bytes_pop(b)}",
    );
    for name in [
        "vec_del",
        "vec_pop_back",
        "vec_pop_front",
        "bytes_del",
        "bytes_pop",
    ] {
        assert!(imports(&raw, name), "{name}");
    }
    let only = emitted("pub fn pop(v:Vec<u32>)->Vec<u32>{let mut a=v; let _=a.pop_back(); a}");
    assert!(imports(&only, "vec_pop_back"));
    assert!(!imports(&only, "vec_del"));
}
