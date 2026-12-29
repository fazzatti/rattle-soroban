//! Run the same contract with and without the page-free private rows.
//! Reuse each instance after an unrelated method has grown the page.
use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Instance, Linker, Module, Store};
use wasmparser::{Operator, Parser, Payload};

const TRAILS: &str = include_str!("../parity/trails/contract.rt");
const MOSAIC: &str = include_str!("../parity/mosaic/contract.rt");

fn compile(source: &str, goal: OptimizationGoal) -> (Program, Vec<u8>, Layout) {
    let mut program = crate::soroban::build(source).unwrap();
    program.defs.optimization = goal;
    frontend::constants::simplify(&mut program);
    forward_rows(&mut program);
    let before = program.methods.clone();
    let (wasm, layout) = encode(&program).unwrap();
    lift::decode(&mut program, &wasm).unwrap();
    for (m, original) in program.methods.iter().zip(before) {
        assert_eq!(m.code, original.code, "{}", m.name);
    }
    (program, wasm, layout)
}

#[derive(Default)]
struct Vectors(Vec<Vec<i64>>);

impl Vectors {
    fn push(&mut self, data: Vec<i64>) -> i64 {
        let handle = (self.0.len() as i64) << 33 | 75;
        self.0.push(data);
        handle
    }
    fn get(&self, handle: i64) -> &[i64] {
        assert_eq!(handle as u32, 75);
        &self.0[(handle as u64 >> 33) as usize]
    }
}

struct Guest {
    instance: Instance,
    store: Store<Vectors>,
}

impl Guest {
    fn new(wasm: &[u8]) -> Self {
        let engine = Engine::default();
        let module = Module::new(&engine, wasm).unwrap();
        let mut linker = Linker::new(&engine);
        linker
            .func_wrap(
                "v",
                "g",
                |mut c: Caller<'_, Vectors>, pos: i64, len: i64| {
                    assert_eq!((pos as u32, len as u32), (4, 4));
                    let at = (pos as u64 >> 32) as usize;
                    let width = (len as u64 >> 32) as usize;
                    let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                    let data = mem.data(&c)[at..at + width * 8]
                        .chunks_exact(8)
                        .map(|b| i64::from_le_bytes(b.try_into().unwrap()))
                        .collect();
                    c.data_mut().push(data)
                },
            )
            .unwrap();
        linker
            .func_wrap("v", "6", |mut c: Caller<'_, Vectors>, v: i64, item: i64| {
                let mut items = c.data().get(v).to_vec();
                items.push(item);
                c.data_mut().push(items)
            })
            .unwrap();
        linker
            .func_wrap("v", "1", |c: Caller<'_, Vectors>, v: i64, i: i64| {
                assert_eq!(i as u32, 4);
                c.data().get(v)[(i as u64 >> 32) as usize]
            })
            .unwrap();
        for name in ["_", "0"] {
            linker
                .func_wrap("i", name, |_: i64| -> i64 { unreachable!() })
                .unwrap();
        }
        let mut store = Store::new(&engine, Vectors::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        Guest { instance, store }
    }
    fn pages(&self) -> u64 {
        self.instance
            .get_memory(&self.store, "memory")
            .unwrap()
            .size(&self.store)
    }
    fn call(&mut self, method: &str, n: usize) -> Option<Vec<i64>> {
        let a = u32val(n ^ 97);
        let b = u32val(90);
        let c = u32val(n);
        let value = if method == "text" {
            self.instance
                .get_typed_func::<(i64, i64), i64>(&self.store, method)
                .unwrap()
                .call(&mut self.store, (a, b))
        } else {
            self.instance
                .get_typed_func::<(i64, i64, i64), i64>(&self.store, method)
                .unwrap()
                .call(&mut self.store, (a, b, c))
        }
        .ok()?;
        Some(if value as u32 == 75 {
            self.store.data().get(value).to_vec()
        } else {
            vec![value]
        })
    }
}

#[test]
fn checked_reads_slices_data_and_final_tuples_work_on_both_sides_of_growth() {
    for (source, cold, warm) in [
        (
            TRAILS,
            ["awards", "order", "queue", "prefix", "relation", "pairs"],
            "channels",
        ),
        (
            MOSAIC,
            ["cut", "fit", "checked", "slides", "blocks", "text"],
            "join",
        ),
    ] {
        let (_, reference, normal) = compile(source, OptimizationGoal::Cpu);
        let (mut program, mut wasm, layout) = compile(source, OptimizationGoal::Memory);
        assert!(!normal.helpers.contains(&Helper::ScratchRead));
        assert!(layout.helpers.contains(&Helper::ScratchRead));
        assert!((1..=WORDS).contains(&layout.mutable_globals));
        assert!(wasm.len() <= reference.len() + 1536);
        let mut left = Guest::new(&reference);
        let mut right = Guest::new(&wasm);
        assert_eq!((left.pages(), right.pages()), (1, 0));
        for pages in [0, 1] {
            if pages == 1 {
                let expected = left.call(warm, 2).unwrap();
                assert_eq!(right.call(warm, 2).unwrap(), expected);
            }
            for name in cold {
                for n in [0, 1, 2, 3, 4, 5, u32::MAX as usize] {
                    let expected = left.call(name, n);
                    if n == 2 {
                        assert!(expected.is_some(), "{name}");
                    }
                    assert_eq!(right.call(name, n), expected, "{name}({n})");
                    assert_eq!(right.pages(), pages, "{name}");
                }
            }
        }
        let mut slot = None;
        for section in Parser::new(0).parse_all(&wasm) {
            if let Payload::CodeSectionEntry(body) = section.unwrap() {
                for op in body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                {
                    let (op, pc) = op.unwrap();
                    if matches!(op, Operator::GlobalSet { global_index: 0 }) {
                        slot = Some(pc + 1);
                    }
                }
            }
        }
        wasm[slot.unwrap()] = 1;
        assert!(lift::decode(&mut program, &wasm).is_err());
    }
}

#[test]
fn observers_indirect_calls_and_small_gains_keep_the_original_plan() {
    let add = |method: &str| {
        MOSAIC
            .replace("impl Mosaic {", &format!("impl Mosaic {{ {method}"))
            .replace(
                "{contract,contractimpl}",
                "{contract,contractimpl,Bytes,Val}",
            )
    };
    let small = r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl};
        #[contract] pub struct Small;
        #[contractimpl] impl Small {
            pub fn first(x:u32,n:u32)->(u32,u32) {
                let a=[x,1u32,2]; (a[n as usize],x)
            }
            pub fn next(x:u32,n:u32)->(u32,u32) {
                let a=[x,2u32,3]; (a[n as usize],x)
            }
            pub fn last(x:u32,n:u32)->(u32,u32) {
                let a=[x,3u32,4]; (a[n as usize],x)
            }
            pub fn wide(x:u32,n:u32)->(u32,u32) {
                let a=[x,1u32,2,3,4,5,6]; (a[n as usize],x)
            }
        }"#;
    for source in [
        add("pub fn raw(at:u32)->Bytes {host::bytes_new_from_linear_memory(at,8)}"),
        add("pub fn read(v:Val)->u64 {v.get_payload()}"),
        add("pub fn indirect(x:u32)->u32 {value(x)}") + "\nfn value(x:u32)->u32 {x}",
        small.to_owned(),
        // A scalar export already enables the ordinary lazy page plan.
        small.replace("impl Small {", "impl Small { pub fn scalar(x:u32)->u32{x}"),
        include_str!("../parity/ring/contract.rt").to_owned(),
        include_str!("../parity/indexing/contract.rt").to_owned(),
    ] {
        let (_, _, layout) = compile(&source, OptimizationGoal::Memory);
        assert!(!layout.helpers.contains(&Helper::ScratchRead));
    }
}

#[test]
fn a_repeated_pack_or_an_indirect_vector_keeps_the_loop_bound() {
    let pack = Call {
        op: Op::Pack(vec![]),
        args: vec![Ty::U32, Ty::U32],
        ret: Ty::Tuple(vec![Ty::U32, Ty::U32]),
    };
    let mut layout = Layout::default();
    layout.intern(Helper::Typed(pack.clone()));
    layout.intern(Helper::Vector(2));
    let mut method = Method {
        name: "tuples".into(),
        locals: vec![],
        code: vec![Step::Call(pack)],
        rules: vec![],
        iteration: None,
        sum_source: None,
    };
    let users = [true, true];
    for (uses, valid) in [([1, 0], true), ([2, 0], false), ([1, 1], false)] {
        let root = Dependencies::of(&method, &uses, &[], false);
        assert_eq!(terminal(&method, &root, &layout, &users), valid);
    }
    method.code.push(Step::Return);
    let root = Dependencies::of(&method, &[1, 0], &[], false);
    assert!(!terminal(&method, &root, &layout, &users));
}

#[test]
fn unknown_writer_patterns_and_relocated_calls_are_ineligible() {
    let pack = Helper::Buffer(Call {
        op: Op::Pack(vec![]),
        args: vec![Ty::U32],
        ret: Ty::Vec(Box::new(Ty::U32)),
    });
    let mut b = Adapter::default();
    assert!(row(&pack, &b).is_none());
    b.ops = vec![
        G(1),
        I::I32WrapI64,
        G(0),
        I::I64Store(w::MemArg {
            align: 3,
            offset: 0,
            memory_index: 0,
        }),
        G(1),
    ];
    assert!(matches!(row(&pack, &b), Some(Row::Pack(1))));
    // The store sequence is correct, but returning an arbitrary constant
    // instead of the destination would lose the private row identity.
    b.ops[4] = K(1);
    assert!(row(&pack, &b).is_none());
    b.ops[4] = G(1);
    b.dynamic.push(0);
    assert!(row(&pack, &b).is_none());
    b.dynamic.clear();
    b.checks.push((0, 0));
    assert!(row(&pack, &b).is_none());
    b.checks.clear();
    b.ops[0] = G(0);
    assert!(row(&pack, &b).is_none());
    b.ops[4] = G(0);
    assert!(row(&pack, &b).is_none());
    let read = Helper::Buffer(Call {
        op: Op::Host("vec_get".into()),
        args: vec![Ty::Vec(Box::new(Ty::U32)), Ty::U32],
        ret: Ty::U32,
    });
    assert!(row(&read, &b).is_none());
}
