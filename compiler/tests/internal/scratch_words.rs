use super::*;
use crate::OptimizationGoal;
use wasmi::{Engine, Instance, Linker, Module, Store};
use wasmparser::{Operator, Parser, Payload};

fn guest(source: &str, goal: OptimizationGoal) -> (Program, Vec<u8>, Layout) {
    let mut p = crate::soroban::build(source).unwrap();
    p.defs.optimization = goal;
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let (wasm, layout) = encode(&p).unwrap();
    lift::decode(&mut p, &wasm).unwrap();
    (p, wasm, layout)
}

fn instance(wasm: &[u8], expected_pages: u64) -> (Store<()>, Instance) {
    let engine = Engine::default();
    let module = Module::new(&engine, wasm).unwrap();
    let mut store = Store::new(&engine, ());
    let vm = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    assert_eq!(
        vm.get_memory(&store, "memory").unwrap().size(&store),
        expected_pages
    );
    (store, vm)
}

#[test]
fn fixed_destinations_preserve_utf8_fields_and_reject_retargeted_writes() {
    let source = include_str!("../parity/fields/contract.rt");
    let (_, reference, _) = guest(source, OptimizationGoal::Cpu);
    let (mut p, mut wasm, layout) = guest(source, OptimizationGoal::Memory);
    assert_eq!(layout.mutable_globals, 12);
    assert_eq!(layout.imports, 0);
    let (mut a, left) = instance(&reference, 1);
    let (mut b, right) = instance(&wasm, 0);
    let tag = |x: u32| ((x as i64) << 32) | 4;
    let mut methods = 0;
    for method in &p.methods {
        if !p.defs.functions[&method.name].public {
            continue;
        }
        let read = left
            .get_typed_func::<(i64, i64), i64>(&a, &method.name)
            .unwrap();
        let indexed = right
            .get_typed_func::<(i64, i64), i64>(&b, &method.name)
            .unwrap();
        // Reuse both VMs, alternating valid and invalid UTF-8 and delimiter positions.
        for bytes in [
            *b"a/b/",
            [0xff; 4],
            *b"..a.",
            [0xc3, 0xa9, 0x20, 0x61],
            [0xe2, 0x82, 0xac, 0x2f],
            [0xf0, 0x90, 0x80, 0x80],
            *b"a\r\nb",
            [0; 4],
        ] {
            let word = tag(u32::from_be_bytes(bytes));
            for i in [0, 1, 2, 3, 4, u32::MAX] {
                let args = (word, tag(i));
                assert_eq!(
                    read.call(&mut a, args).unwrap(),
                    indexed.call(&mut b, args).unwrap(),
                    "{} {bytes:?} {i}",
                    method.name
                );
            }
        }
        assert!(indexed.call(&mut b, (5, 4)).is_err());
        methods += 1;
    }
    assert_eq!(methods, 15);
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
    let slot = slot.unwrap();
    assert_eq!(wasm[slot], 0);
    wasm[slot] = 1;
    assert!(lift::decode(&mut p, &wasm).is_err());
}

#[test]
fn every_branch_reads_one_exact_word_and_invalid_addresses_trap() {
    for n in [1, 4, MAX_WORDS] {
        let mut types = w::TypeSection::new();
        types.ty().function([I64], [I64]);
        let mut funcs = w::FunctionSection::new();
        funcs.function(0);
        let mut globals = w::GlobalSection::new();
        for i in 0..n {
            globals.global(
                w::GlobalType {
                    val_type: I64,
                    mutable: true,
                    shared: false,
                },
                &w::ConstExpr::i64_const(!((i as i64) << 32)),
            );
        }
        let mut exports = w::ExportSection::new();
        exports.export("read", w::ExportKind::Func, 0);
        let mut body = w::Function::new([]);
        for op in dispatch(n).ops {
            body.instruction(&op);
        }
        body.instruction(&I::End);
        let mut code = w::CodeSection::new();
        code.function(&body);
        let mut binary = w::Module::new();
        binary
            .section(&types)
            .section(&funcs)
            .section(&globals)
            .section(&exports)
            .section(&code);
        let engine = Engine::default();
        let module = Module::new(&engine, &binary.finish()[..]).unwrap();
        let mut store = Store::new(&engine, ());
        let vm = Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let read = vm.get_typed_func::<i64, i64>(&store, "read").unwrap();
        for i in 0..n as i64 {
            assert_eq!(read.call(&mut store, 8 * i).unwrap(), !(i << 32));
            for j in 1..8 {
                assert!(read.call(&mut store, 8 * i + j).is_err());
            }
        }
        for invalid in [(8 * n) as i64, 1 << 32, (1 << 32) + 80] {
            assert!(read.call(&mut store, invalid).is_err());
        }
    }
}

#[test]
fn unknown_sites_nonword_access_and_late_relocations_fail_closed() {
    let (p, _, _) = guest(
        include_str!("../parity/margins/contract.rt"),
        OptimizationGoal::Memory,
    );
    let spaces = linear::Space::plans(&p);
    let mut sites = Sites::new(&spaces).unwrap();
    let s = &spaces[0];
    sites.record(0, s, 0);
    sites.record(0, s, 1);
    assert!(sites.writers[&0].1.is_none());
    let mut layout = Layout {
        word_sites: Some(sites),
        ..Layout::default()
    };
    let mut c = Call {
        op: Op::Data(vec![1]),
        args: vec![],
        ret: Ty::Bytes,
    };
    layout.intern(Helper::Buffer(c.clone()));
    let arg = w::MemArg {
        offset: 0,
        align: 3,
        memory_index: 0,
    };
    assert!(access(&layout, 0, &I::I64Store(arg), 32).is_none());
    layout
        .word_sites
        .as_mut()
        .unwrap()
        .writers
        .insert(0, (1, Some((0, 1))));
    assert!(matches!(
        access(&layout, 0, &I::I64Store(arg), 32),
        Some(Access::Set(0))
    ));
    for offset in [1, 4, 8, u64::MAX] {
        assert!(access(&layout, 0, &I::I64Store(w::MemArg { offset, ..arg }), 32).is_none());
    }
    c.op = Op::Host("bytes_get".into());
    layout.intern(Helper::Buffer(c.clone()));
    assert!(access(&layout, 1, &I::I64Load8U(arg), 32).is_none());
    assert!(access(&layout, 1, &I::I32Load(arg), 32).is_none());
    c.op = Op::Host("bytes_put".into());
    layout.intern(Helper::Buffer(c));
    assert!(access(&layout, 2, &I::I64Load(arg), 32).is_none());
    layout.intern(Helper::ArrayInput);
    assert!(access(&layout, 3, &I::I64Load(arg), 32).is_none());
    let pool = Pool::default();
    // A planned region with all accesses folded away needs no globals.
    let mut folded = vec![Adapter {
        ops: vec![G(0)],
        ..Adapter::default()
    }];
    private_words(&pool, &mut layout, &mut folded, &[], 32);
    assert!(layout.globals.is_empty());
    assert!(matches!(folded[0].ops.as_slice(), [G(0)]));
    let mut bodies = vec![
        Adapter {
            ops: vec![P(0), G(0), I::I64Store(arg)],
            ..Adapter::default()
        },
        Adapter {
            ops: vec![P(0), I::I64Load(arg), I::Call(0)],
            checks: vec![(2, 0)],
            ..Adapter::default()
        },
        Adapter::default(),
        Adapter::default(),
    ];
    for bad in [I::MemorySize(0), I::I64Store8(arg)] {
        bodies[2].ops.push(bad);
        private_words(&pool, &mut layout, &mut bodies, &[], 32);
        assert!(layout.globals.is_empty());
        bodies[2].ops.clear();
    }
    bodies[2].dynamic.push(0);
    private_words(&pool, &mut layout, &mut bodies, &[], 32);
    assert!(layout.globals.is_empty());
    bodies[2].dynamic.clear();
    private_words(&pool, &mut layout, &mut bodies, &[], 32);
    assert_eq!(layout.globals, [0; 4]);
    assert!(matches!(bodies[0].ops.last(), Some(I::Drop)));
    assert_eq!(bodies[1].checks, [(2, 4), (3, 0)]);
}
