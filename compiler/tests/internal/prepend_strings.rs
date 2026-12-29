use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Linker, Module, Store};

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, Bytes, Env, String};
#[contract] pub struct Format;
#[contractimpl] impl Format {
    pub fn run(e: Env, base: String, n: u32) -> String {
        let marker = String::from_str(&e, "marker");
        if n == 99 { return marker; }
        let mut i = n;
        let mut suffix = Bytes::new(&e);
        #[bounded(16)]
        while i > 0 && suffix.len() < 17 {
            suffix.insert(0, (254 + i) as u8);
            i -= 1;
        }
        let mut prefix = base.to_bytes();
        prefix.append(&suffix);
        prefix.to_string()
    }
}"#;

fn program(source: &str, goal: OptimizationGoal) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p.defs.optimization = goal;
    p
}

fn imports(wasm: &[u8]) -> BTreeSet<&'static str> {
    let module = Module::new(&Engine::default(), wasm).unwrap();
    module
        .imports()
        .map(|i| {
            host::IMPORTS
                .iter()
                .find(|h| (h.1, h.2) == (i.module(), i.name()))
                .unwrap()
                .0
        })
        .collect()
}

const INPUT: i64 = (1 << 32) | 73;
const OUTPUT: i64 = (3 << 32) | 73;

#[derive(Default)]
struct Trace {
    input: Vec<u8>,
    override_len: Option<u32>,
    copies: Vec<usize>,
    values: Vec<Vec<u8>>,
}

fn size(word: i64) -> usize {
    assert_eq!(word as u32, 4);
    (word as u64 >> 32) as usize
}

fn strings(engine: &Engine) -> Linker<Trace> {
    let mut linker = Linker::new(engine);
    let (_, module, field, _, _) = *host::get(LENGTH).unwrap();
    linker
        .func_wrap(module, field, |c: Caller<'_, Trace>, h: i64| {
            assert_eq!(h, INPUT);
            let n = c.data().override_len.unwrap_or(c.data().input.len() as u32);
            (i64::from(n) << 32) | 4
        })
        .unwrap();
    let (_, module, field, _, _) = *host::get(COPY).unwrap();
    linker
        .func_wrap(
            module,
            field,
            |mut c: Caller<'_, Trace>, h: i64, offset: i64, at: i64, len: i64| {
                assert_eq!(
                    (h, size(offset), size(len)),
                    (INPUT, 0, c.data().input.len())
                );
                let base = size(at);
                assert!(base >= 16 && base.is_multiple_of(8));
                c.data_mut().copies.push(base);
                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                let bytes = c.data().input.clone();
                memory.write(&mut c, base, &bytes).unwrap();
                2i64
            },
        )
        .unwrap();
    let (_, module, field, _, _) = *host::get(STRING).unwrap();
    linker
        .func_wrap(
            module,
            field,
            |mut c: Caller<'_, Trace>, at: i64, len: i64| {
                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                let mut bytes = vec![0; size(len)];
                memory.read(&c, size(at), &mut bytes).unwrap();
                c.data_mut().values.push(bytes);
                OUTPUT
            },
        )
        .unwrap();
    linker
}

#[test]
fn a_raw_prefix_and_suffix_survive_growth_without_touching_static_data() {
    for goal in [OptimizationGoal::Memory, OptimizationGoal::Cpu] {
        let mut p = program(SOURCE, goal);
        let original = p.methods[0].code.clone();
        let (wasm, _) = encode(&p).unwrap();
        assert_eq!(imports(&wasm), BTreeSet::from([LENGTH, COPY, STRING]));
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut store = Store::new(&engine, Trace::default());
        let vm = strings(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let run = vm.get_typed_func::<(i64, i64), i64>(&store, "run").unwrap();
        let memory = vm.get_memory(&store, "memory").unwrap();
        let argument = |n: usize| ((n as i64) << 32) | 4;
        let mut boundary = 0;
        for (case, n) in [0, 2, 16, 16, 3, 1].into_iter().enumerate() {
            let mut expected = match case {
                0 => vec![],
                1 => "東京/π/🌐/".as_bytes().to_vec(),
                2 => vec![0x80; boundary - n],
                3 => vec![0xff; boundary - n + 1],
                4 => "🌐".repeat(50_000).into_bytes(),
                _ => vec![0x80, 0, 0xff, 0xc1],
            };
            store.data_mut().input = expected.clone();
            store.data_mut().values.clear();
            assert_eq!(run.call(&mut store, (INPUT, argument(n))).unwrap(), OUTPUT);
            expected.extend((1..=n).map(|i| (254 + i) as u8));
            assert_eq!(store.data().values, [b"marker".to_vec(), expected]);
            let at = store.data().copies[0];
            assert_eq!(store.data().copies[case], at);
            boundary = 65536 - at;
            let pages = [1, 1, 1, 2, 4, 4][case];
            assert_eq!(memory.data(&store).len(), 65536 * pages);
        }
        // The bound, the ABI check and the wide end check must each
        // reject before copying even the first prefix byte.
        assert!(run.call(&mut store, (INPUT, argument(17))).is_err());
        assert!(run.call(&mut store, (72, argument(1))).is_err());
        store.data_mut().override_len = Some(u32::MAX);
        assert!(run.call(&mut store, (INPUT, argument(1))).is_err());
        assert_eq!(store.data().copies.len(), 6);
        assert_eq!(memory.data(&store).len(), 4 * 65536);
        lift::decode(&mut p, &wasm).unwrap();
        assert_eq!(p.methods[0].code, original);
    }
}

#[test]
fn collectible_replays_both_conversions_and_keeps_other_codec_calls() {
    let source = include_str!("../../../examples/collectible/collectible.rt");
    let mut p = program(source, OptimizationGoal::Memory);
    let id = p
        .methods
        .iter()
        .position(|m| m.name == "token_uri")
        .unwrap();
    let original = p.methods[id].code.clone();
    let (wasm, _) = encode(&p).unwrap();
    let hosts = imports(&wasm);
    assert!([COPY, STRING, LENGTH].iter().all(|h| hosts.contains(h)));
    assert!([PREFIX, APPEND, RESULT].iter().all(|h| !hosts.contains(h)));
    lift::decode(&mut p, &wasm).unwrap();
    assert_eq!(p.methods[id].code, original);
}

#[test]
fn another_user_of_either_bytes_value_pins_the_original_conversion() {
    let p = crate::soroban::build(SOURCE).unwrap();
    let mut method = p.methods[0].clone();
    let sig = &p.defs.functions[&method.name];
    assert!(terminal(&method, sig));
    method.code.pop();
    assert!(!terminal(&method, sig));
    method.code.truncate(3);
    assert!(!terminal(&method, sig));
    method.code.push(Step::Bounded(vec![], vec![], 1));
    assert!(!terminal(&method, sig));
    for extra in [
        "pub fn original(base: String) -> Bytes { base.to_bytes() }",
        "pub fn render(bytes: Bytes) -> String { bytes.to_string() }",
        "pub fn extend(a: Bytes, b: Bytes) -> Bytes { let mut out = a; out.append(&b); out }",
    ] {
        let source = SOURCE.replace("impl Format {", &format!("impl Format {{ {extra}"));
        let p = program(&source, OptimizationGoal::Memory);
        let (wasm, _) = encode(&p).unwrap();
        let hosts = imports(&wasm);
        assert!([PREFIX, APPEND, RESULT].iter().all(|h| hosts.contains(h)));
        assert!(!hosts.contains(COPY));
    }
}
