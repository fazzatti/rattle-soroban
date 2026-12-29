//! Run the actual lifted formatter with a host that can supply only the
//! bulk relative words. Any prior object allocation or later host lookup
//! of an input word is a failure, even if it would print the same text.
use super::*;
use soroban_env_common::Val;
use wasmi::{Caller, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc};

#[derive(Default)]
struct State {
    words: Vec<u64>,
    advertised: usize,
    capture: Option<usize>,
    lengths: Vec<(i64, usize)>,
    reads: Vec<(i64, Vec<u64>)>,
    fragments: Vec<i64>,
    contexts: Vec<(i64, [i64; 3])>,
    bytes: Vec<Vec<u8>>,
    writes: usize,
    copied: usize,
    limits: StoreLimits,
}

impl State {
    fn add(&mut self, text: Vec<u8>) -> i64 {
        assert!(self.advertised == 0 || self.capture.is_some());
        assert!(self.reads.is_empty());
        let handle = (self.bytes.len() as i64) << 33 | 72;
        self.copied += text.len();
        self.bytes.push(text);
        handle
    }

    fn bytes(&self, handle: i64) -> &[u8] {
        assert_eq!(handle as u32, 72);
        &self.bytes[(handle as u64 >> 33) as usize]
    }
}

fn number(word: i64) -> usize {
    assert_eq!(word as u32, 4);
    (word as u64 >> 32) as usize
}

struct Vm {
    store: Store<State>,
    run: TypedFunc<i64, i64>,
    one: TypedFunc<i64, i64>,
    many: TypedFunc<(i64, i64, i64), i64>,
    preview: TypedFunc<i64, i64>,
    mixed: TypedFunc<(i64, i64), i64>,
    ordered: TypedFunc<(i64, i64), i64>,
    memory: wasmi::Memory,
    dynamic: usize,
}

impl Vm {
    fn new(padding: usize) -> Self {
        let mut p = crate::soroban::build(
            r#"#![dialect(Rust)]
#![soroban]
extern crate alloc;
use soroban_sdk::*;
use soroban_sdk::auth::ContractContext;
#[contract]
pub fn run(e: Env, items: Vec<Val>) -> Bytes {
    let text = alloc::format!("{items:?}");
    Bytes::from_slice(&e, text.as_bytes())
}
#[contract]
pub fn one(e: Env, items: Vec<Val>) -> Bytes {
    let s = alloc::format!("prefix {items:?}!");
    Bytes::from_slice(&e, s.as_bytes())
}
#[contract]
pub fn many(e: Env, items: Vec<Val>, more: Vec<Val>, empty: Vec<Val>) -> Bytes {
    let s = alloc::format!("prefix {2:?} {1:?} {0:?} {1:?}!", items, more, empty);
    Bytes::from_slice(&e, s.as_bytes())
}
#[contract]
pub fn preview(e: Env, raw: Val) -> Bytes {
    let c: ContractContext = FromVal::from_val(&e, &raw);
    let text = alloc::format!("Read {c:?}");
    Bytes::from_slice(&e, text.as_bytes())
}
#[contract]
pub fn mixed(e: Env, raw: Val, xs: Vec<Val>) -> Bytes {
    let c: ContractContext = FromVal::from_val(&e, &raw);
    let alias = c;
    let text = alloc::format!("A={alias:?} X={xs:?} B={alias:?}");
    Bytes::from_slice(&e, text.as_bytes())
}
#[contract]
pub fn ordered(e: Env, first: Val, second: Val) -> Bytes {
    let a: ContractContext = FromVal::from_val(&e, &first);
    let b: ContractContext = FromVal::from_val(&e, &second);
    let text = alloc::format!("{b:?} + {a:?} + {b:?}");
    Bytes::from_slice(&e, text.as_bytes())
}
#[contract]
pub fn array(n: u32) -> u32 {
    let mut a = [1u32, n, 3];
    let (l,r) = a.split_at_mut(1);
    l[0] = r[0];
    r[0] = 2;
    a[0]
}
#[contract]
pub fn data(e: Env) -> Bytes { Bytes::new(&e) }
"#,
        )
        .unwrap();
        // Force static data and private array intervals to exist after
        // collection of the formatter, including across page boundaries.
        let data = p.methods.iter_mut().find(|m| m.name == "data").unwrap();
        data.code = Expr::call(Op::Data(vec![0x6b; padding]), vec![], Ty::Bytes).code;
        let array = p.methods.iter().find(|m| m.name == "array").unwrap();
        let private = linear::Space::plan(&p, array).bytes();
        assert!(private > 0);
        let wasm = emit(&p).unwrap();
        decode(&mut p, &wasm).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        // A checked ContractContext unpack supplies every field. Do
        // not link map_get. Redacted labels require no separate fetch.
        linker
            .func_wrap(
                "m",
                "c",
                |mut c: Caller<'_, State>, raw: i64, keys: i64, output: i64, count: i64| {
                    let (expected, values) = c.data_mut().contexts.remove(0);
                    assert_eq!(raw, expected);
                    assert_eq!(number(count), 3);
                    let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                    for (i, name) in ["args", "contract", "fn_name"].iter().enumerate() {
                        let data = mem.data(&c);
                        let pos = number(keys) + 8 * i;
                        let ptr =
                            u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
                        let len =
                            u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
                        assert_eq!(&data[ptr..ptr + len], name.as_bytes());
                        mem.write(&mut c, number(output) + 8 * i, &values[i].to_le_bytes())
                            .unwrap();
                    }
                    2i64
                },
            )
            .unwrap();
        linker
            .func_wrap("m", "9", |_keys: i64, _data: i64, _count: i64| 76i64)
            .unwrap();
        linker
            .func_wrap("v", "3", |mut c: Caller<'_, State>, handle: i64| {
                if !c.data().lengths.is_empty() {
                    let (expected, n) = c.data_mut().lengths.remove(0);
                    assert_eq!(handle, expected);
                    return u32val(n);
                }
                assert_eq!(handle, 75);
                u32val(c.data().advertised)
            })
            .unwrap();
        linker
            .func_wrap(
                "v",
                "h",
                |mut c: Caller<'_, State>, handle: i64, p: i64, n: i64| {
                    assert!(c.data().bytes.is_empty());
                    let words = if c.data().reads.is_empty() {
                        assert_eq!(handle, 75);
                        assert!(c.data().capture.is_none());
                        c.data().words.clone()
                    } else {
                        let (expected, words) = c.data_mut().reads.remove(0);
                        assert_eq!(handle, expected);
                        words
                    };
                    assert_eq!(number(n), words.len());
                    assert_eq!(number(p) % 8, 0);
                    let bytes: Vec<_> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                    let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                    mem.write(&mut c, number(p), &bytes).unwrap();
                    c.data_mut().capture = Some(number(p));
                    2i64
                },
            )
            .unwrap();
        linker
            .func_wrap("v", "g", |mut c: Caller<'_, State>, p: i64, n: i64| {
                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                let start = number(p);
                let fragments = memory.data(&c)[start..start + number(n) * 8]
                    .chunks_exact(8)
                    .map(|b| i64::from_le_bytes(b.try_into().unwrap()))
                    .collect();
                c.data_mut().fragments = fragments;
                8i64 << 32 | 75
            })
            .unwrap();
        linker
            .func_wrap("v", "1", |c: Caller<'_, State>, v: i64, i: i64| {
                assert_eq!(v, 8i64 << 32 | 75);
                c.data().fragments[number(i)]
            })
            .unwrap();
        linker
            .func_wrap("b", "3", |mut c: Caller<'_, State>, p: i64, n: i64| {
                let mut part = vec![0; number(n)];
                assert!(part.len() <= BLOCK);
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                mem.read(&c, number(p), &mut part).unwrap();
                c.data_mut().writes += 1;
                c.data_mut().add(part)
            })
            .unwrap();
        linker
            .func_wrap("b", "e", |mut c: Caller<'_, State>, a: i64, b: i64| {
                let joined = [c.data().bytes(a), c.data().bytes(b)].concat();
                c.data_mut().add(joined)
            })
            .unwrap();
        let mut store = Store::new(&engine, State::default());
        store.limiter(|s| &mut s.limits);
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = instance.get_typed_func(&store, "run").unwrap();
        let one = instance.get_typed_func(&store, "one").unwrap();
        let many = instance.get_typed_func(&store, "many").unwrap();
        let preview = instance.get_typed_func(&store, "preview").unwrap();
        let mixed = instance.get_typed_func(&store, "mixed").unwrap();
        let ordered = instance.get_typed_func(&store, "ordered").unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        let data = memory.data_mut(&mut store);
        let start = (data.iter().rposition(|b| *b != 0).unwrap() + 1).next_multiple_of(8);
        assert!(start >= padding);
        data[start..].fill(0xa5);
        let dynamic = (start + private).next_multiple_of(8);
        Self {
            store,
            run,
            one,
            many,
            preview,
            mixed,
            ordered,
            memory,
            dynamic,
        }
    }

    fn check(&mut self, words: Vec<u64>) {
        let n = words.len();
        let expected = words
            .iter()
            .map(|&w| format!("Ok({:?})", Val::from_payload(w)))
            .collect::<Vec<_>>();
        let expected = format!("Vec({})", expected.join(", "));
        let before = self.memory.data(&self.store).to_vec();
        *self.store.data_mut() = State {
            advertised: n,
            words,
            ..State::default()
        };
        let handle = self.run.call(&mut self.store, 75).unwrap();
        let s = self.store.data();
        assert_eq!(
            std::str::from_utf8(s.bytes(handle)).unwrap(),
            expected,
            "n={n}"
        );
        let chunks = n.div_ceil(CHUNK).max(1);
        assert_eq!(s.writes, chunks);
        assert_eq!(s.bytes.len(), chunks * 2 - 1);
        assert!(s.copied <= expected.len() * (1 + chunks.next_power_of_two().ilog2() as usize));
        let data = self.memory.data(&self.store);
        if n == 0 {
            assert_eq!(data, before);
            assert_eq!(s.capture, None);
            return;
        }
        let start = self.dynamic + BLOCK + 8 * LEVELS;
        assert_eq!(s.capture, Some(start));
        assert_eq!(&data[..self.dynamic], &before[..self.dynamic]);
        let end = start + 8 * n;
        let required = end.next_multiple_of(65536);
        assert_eq!(data.len(), required.max(before.len()));
        for (bytes, raw) in data[start..end].chunks_exact(8).zip(&s.words) {
            assert_eq!(bytes, raw.to_le_bytes());
        }
        let mut expected_tail = before;
        expected_tail.resize(data.len(), 0);
        assert_eq!(&data[end..], &expected_tail[end..]);
    }
}

#[test]
fn authorization_decodes_follow_source_order_and_reads_follow_display_order() {
    let mut vm = Vm::new(17);
    let (first, second) = (76, 2i64 << 32 | 76);
    let (a, b) = (4i64 << 32 | 75, 8i64 << 32 | 75);
    let ctx = |h| {
        format!("ContractContext {{ contract: Address(..), fn_name: Symbol(..), args: Vec(Ok(Bytes(obj#{h}))) }}")
    };
    let bytes = |h: u64| vec![h << 32 | 72];
    *vm.store.data_mut() = State {
        contexts: vec![(first, [a, 77, 14]); 2],
        lengths: vec![(a, 1), (b, 1), (a, 1)],
        reads: vec![(a, bytes(8)), (b, bytes(10)), (a, bytes(12))],
        ..State::default()
    };
    let result = vm.mixed.call(&mut vm.store, (first, b)).unwrap();
    let s = vm.store.data();
    assert!(s.contexts.is_empty() && s.reads.is_empty());
    assert_eq!(
        s.bytes(result),
        format!("A={} X=Vec(Ok(Bytes(obj#10))) B={}", ctx(8), ctx(12)).as_bytes()
    );
    let inputs = [(first, [a, 77, 14]), (second, [b, 77, 14])];
    *vm.store.data_mut() = State {
        contexts: inputs.repeat(2),
        lengths: vec![(b, 1), (a, 1), (b, 1)],
        reads: vec![(b, bytes(12)), (a, bytes(14)), (b, bytes(16))],
        ..State::default()
    };
    let result = vm.ordered.call(&mut vm.store, (first, second)).unwrap();
    let s = vm.store.data();
    assert!(s.contexts.is_empty() && s.reads.is_empty());
    assert_eq!(
        s.bytes(result),
        format!("{} + {} + {}", ctx(12), ctx(14), ctx(16)).as_bytes()
    );
}

#[test]
fn redacted_fields_are_still_checked_before_reading_relative_arguments() {
    let mut vm = Vm::new(17);
    let fields = [75, 77, 14];
    for i in 0..3 {
        let mut wrong = fields;
        wrong[i] = 4;
        *vm.store.data_mut() = State {
            contexts: vec![(76, wrong)],
            ..State::default()
        };
        assert!(vm.preview.call(&mut vm.store, 76).is_err());
        let state = vm.store.data();
        assert!(state.contexts.is_empty() && state.bytes.is_empty() && state.capture.is_none());
    }
    *vm.store.data_mut() = State {
        contexts: vec![(76, fields); 2],
        words: vec![6u64 << 32 | 72],
        advertised: 1,
        ..State::default()
    };
    let result = vm.preview.call(&mut vm.store, 76).unwrap();
    let state = vm.store.data();
    assert!(state.contexts.is_empty());
    assert_eq!(state.bytes(result), b"Read ContractContext { contract: Address(..), fn_name: Symbol(..), args: Vec(Ok(Bytes(obj#6))) }");
}

#[test]
fn template_occurrences_capture_repeated_handles_before_prefix_or_empty_fragments() {
    let mut vm = Vm::new(17);
    let val = |id: u64| id << 32 | 72;
    let (a, b, c) = (75, 2i64 << 32 | 75, 4i64 << 32 | 75);
    let mut sequence = vec![val(202)];
    sequence.extend((0..8192u64).map(|i| i << 32 | 4));
    let expected = sequence
        .iter()
        .map(|&w| format!("Ok({:?})", Val::from_payload(w)))
        .collect::<Vec<_>>()
        .join(", ");
    *vm.store.data_mut() = State {
        lengths: vec![(c, 0), (b, 1), (a, sequence.len()), (b, 1)],
        reads: vec![(b, vec![val(200)]), (a, sequence), (b, vec![val(204)])],
        ..State::default()
    };
    let out = vm.many.call(&mut vm.store, (a, b, c)).unwrap();
    let s = vm.store.data();
    assert!(s.lengths.is_empty() && s.reads.is_empty());
    assert_eq!(
        std::str::from_utf8(s.bytes(out)).unwrap(),
        format!("prefix Vec() Vec(Ok(Bytes(obj#200))) Vec({expected}) Vec(Ok(Bytes(obj#204)))!")
    );
    *vm.store.data_mut() = State {
        words: vec![val(44)],
        advertised: 1,
        ..State::default()
    };
    let out = vm.one.call(&mut vm.store, a).unwrap();
    assert_eq!(
        vm.store.data().bytes(out),
        b"prefix Vec(Ok(Bytes(obj#44)))!"
    );
}

#[test]
fn cumulative_capture_overflow_traps_before_any_read_or_allocation() {
    let mut vm = Vm::new(17);
    let n = (u32::MAX as usize / 4) + 1;
    vm.store.data_mut().lengths = vec![(75, n); 4];
    let pages = vm.memory.data(&vm.store).len();
    assert!(vm.many.call(&mut vm.store, (75, 75, 75)).is_err());
    assert_eq!(vm.memory.data(&vm.store).len(), pages);
    let s = vm.store.data();
    assert!(s.capture.is_none() && s.bytes.is_empty());
}

#[test]
fn capture_precedes_host_allocations_and_chunk_carries_preserve_order() {
    let mut vm = Vm::new(70_001);
    let mut next = 200u64;
    let mut words = vec![0, 1, 2, 37 << 32 | 4, 0xffff_ffff_0000_0005, u64::MAX];
    for tag in 64..=79 {
        words.push((next << 32) | tag);
        next += 2;
    }
    vm.check(words);
    for n in [
        0, 1, 2, 63, 64, 65, 128, 129, 193, 321, 449, 513, 8193, 16385, 7, 0,
    ] {
        vm.check((0..n).map(|i| (i as u64) << 32 | 4).collect());
    }
}

#[test]
fn every_tag_and_the_longest_error_fit_each_chunk() {
    let mut vm = Vm::new(17);
    let longest = (9u64 << 32) | (0xff_ffff << 8) | 3;
    assert_eq!(format!("{:?}", Val::from_payload(longest)).len(), MAX_VAL);
    vm.check(vec![longest; 2 * CHUNK + 1]);
    vm.check((0..=255).map(|t| (u64::MAX << 8) | t).collect());
}

#[test]
fn wasm32_overflow_and_denied_growth_trap_before_bulk_access() {
    let mut vm = Vm::new(17);
    let before = vm.memory.data(&vm.store).to_vec();
    let safe = (u32::MAX as usize - vm.dynamic - BLOCK - 8 * LEVELS) / 8;
    for n in [safe + 1, u32::MAX as usize, 8192] {
        *vm.store.data_mut() = State {
            advertised: n,
            limits: StoreLimitsBuilder::new().memory_size(before.len()).build(),
            ..State::default()
        };
        assert!(vm.run.call(&mut vm.store, 75).is_err());
        assert_eq!(vm.memory.data(&vm.store), before);
        assert!(vm.store.data().capture.is_none());
        assert!(vm.store.data().bytes.is_empty());
    }
}
