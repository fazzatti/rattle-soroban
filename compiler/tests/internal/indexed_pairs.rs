use super::*;
use wasmi::{Caller, Engine, Linker, Module, Store};

fn pair() -> Adapter {
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let defs = Defs::default();
    let mut body = Body::new(&mut pool, &mut layout, &defs, 2);
    body.new_vector(2);
    body.finish(2)
}

const HOSTS: &[&str] = &["vec_new_from_linear_memory"];

#[test]
fn require_a_disjoint_full_table_and_original_stores() {
    assert!(install(&mut pair(), HOSTS, 16, 65536 - SIZE, 65536 - SIZE));
    for (start, base, total) in [
        (8, 16, 24),
        (16, 17, 32),
        (16, 32, 16),
        (16, 16, 65537 - SIZE),
    ] {
        assert!(!install(&mut pair(), HOSTS, start, base, total));
    }
    assert!(!install(
        &mut pair(),
        &["map_new_from_linear_memory"],
        16,
        16,
        32
    ));
    let mut a = pair();
    a.ops.pop();
    assert!(!install(&mut a, HOSTS, 16, 16, 32));
    let mut a = pair();
    a.checks.push((8, 0));
    assert!(!install(&mut a, HOSTS, 16, 16, 32));
    let mut a = pair();
    a.dynamic.push(0);
    assert!(!install(&mut a, HOSTS, 16, 16, 32));
    let mut a = pair();
    a.locals = 1;
    assert!(!install(&mut a, HOSTS, 16, 16, 32));
}

#[test]
fn both_words_are_checked_on_every_collision_and_after_failed_construction() {
    let mut adapter = pair();
    let base = 65536 - SIZE;
    assert!(install(&mut adapter, HOSTS, 16, base, base));
    let mut types = w::TypeSection::new();
    types.ty().function([I64, I64], [I64]);
    let mut imports = w::ImportSection::new();
    imports.import("test", "construct", w::EntityType::Function(0));
    let mut functions = w::FunctionSection::new();
    functions.function(0);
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
    exports.export("pair", w::ExportKind::Func, 1);
    let mut code = w::CodeSection::new();
    code.function(&adapter.finish(&Layout::default(), 0));
    let mut wasm = w::Module::new();
    wasm.section(&types)
        .section(&imports)
        .section(&functions)
        .section(&memory)
        .section(&exports)
        .section(&code);
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm.finish()[..]).unwrap();
    type Calls = Vec<(i64, i64)>;
    let mut link = Linker::new(&engine);
    link.func_wrap(
        "test",
        "construct",
        move |mut c: Caller<'_, Calls>, p: i64, n: i64| {
            assert_eq!(n, u32val(2));
            assert_eq!(p as u32, 4);
            let offset = (p as u64 >> 32) as usize;
            assert!((base..base + SIZE).contains(&offset));
            assert_eq!((offset - base) % 32, 0);
            let mem = c.get_export("memory").unwrap().into_memory().unwrap();
            let word = |i: usize| {
                i64::from_le_bytes(
                    mem.data(&c)[offset + 8 * i..offset + 8 * (i + 1)]
                        .try_into()
                        .unwrap(),
                )
            };
            let args = (word(0), word(1));
            c.data_mut().push(args);
            if args.0 == -1 {
                return Err(wasmi::Error::new("constructor failed"));
            }
            Ok((c.data().len() as i64) << 32 | 75)
        },
    )
    .unwrap();
    let mut store = Store::new(&engine, Calls::new());
    let vm = link.instantiate_and_start(&mut store, &module).unwrap();
    let f = vm
        .get_typed_func::<(i64, i64), i64>(&store, "pair")
        .unwrap();
    let a = (0i64, 0i64);
    let b = (1 << 8, 0);
    let high = (0, 1i64 << 36);
    let last = (15 << 8, 0);
    let ah = f.call(&mut store, a).unwrap();
    let bh = f.call(&mut store, b).unwrap();
    let lh = f.call(&mut store, last).unwrap();
    assert_ne!(ah, bh);
    assert_eq!(f.call(&mut store, a).unwrap(), ah);
    assert_ne!(f.call(&mut store, high).unwrap(), ah);
    assert_ne!(f.call(&mut store, a).unwrap(), ah);
    assert_eq!(f.call(&mut store, b).unwrap(), bh);
    assert_eq!(f.call(&mut store, last).unwrap(), lh);
    assert!(f.call(&mut store, (-1, 0)).is_err());
    assert!(f.call(&mut store, (-1, 0)).is_err());
    assert_ne!(f.call(&mut store, last).unwrap(), lh);
    assert_eq!(*store.data(), [a, b, last, high, a, (-1, 0), (-1, 0), last]);
    let mem = vm.get_memory(&store, "memory").unwrap();
    assert!(mem.data(&store)[..base].iter().all(|b| *b == 0));
    assert_eq!(mem.data(&store).len(), 65536);
}
