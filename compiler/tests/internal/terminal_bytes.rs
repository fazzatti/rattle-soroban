use super::*;
use wasmi::{Caller, Engine, Linker, Module, Store, TypedFunc};

fn source(result: &str, body: &str) -> Program {
    crate::soroban::build(&format!(
        r#"#![dialect(Rust)]
#![soroban]
extern crate alloc;
use soroban_sdk::{{contract, contractimpl, Bytes, BytesN, Env}};
#[contract]
pub struct Frames;
#[contractimpl]
impl Frames {{
    pub fn run(e:Env,n:u32)->{result} {{ {body} }}
}}"#
    ))
    .unwrap()
}

#[derive(Default)]
struct Trace {
    bytes: Vec<Vec<u8>>,
    tuple: Vec<i64>,
}

fn number(word: i64) -> usize {
    assert_eq!(word as u32, 4);
    (word as u64 >> 32) as usize
}

fn u32val(n: i64) -> i64 {
    n << 32 | 4
}

// Only the two terminal bulk constructors are available. Any host-side
// read, edit, slice, or length query makes instantiation fail.
fn run(mut p: Program) -> (Store<Trace>, TypedFunc<i64, i64>) {
    let original = p.methods[0].code.clone();
    assert!(Space::plans(&p)[0].enabled, "{original:?}");
    let wasm = emit(&p).unwrap();
    lift::decode(&mut p, &wasm).unwrap();
    assert_eq!(p.methods[0].code, original);
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("b", "3", |mut c: Caller<'_, Trace>, at: i64, size: i64| {
            let memory = c.get_export("memory").unwrap().into_memory().unwrap();
            let mut raw = vec![0; number(size)];
            memory.read(&c, number(at), &mut raw).unwrap();
            let handle = (c.data().bytes.len() as i64) << 32 | 72;
            c.data_mut().bytes.push(raw);
            handle
        })
        .unwrap();
    linker
        .func_wrap("v", "g", |mut c: Caller<'_, Trace>, at: i64, size: i64| {
            let memory = c.get_export("memory").unwrap().into_memory().unwrap();
            let mut raw = vec![0; number(size) * 8];
            memory.read(&c, number(at), &mut raw).unwrap();
            assert!(c.data().tuple.is_empty());
            c.data_mut().tuple = raw
                .chunks_exact(8)
                .map(|word| i64::from_le_bytes(word.try_into().unwrap()))
                .collect();
            (c.data().bytes.len() as i64) << 32 | 75
        })
        .unwrap();
    let mut store = Store::new(&engine, Trace::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance.get_typed_func(&store, "run").unwrap();
    (store, run)
}

#[test]
fn only_the_last_view_of_a_bounded_growing_vector_creates_bytes() {
    let p = source(
        "Bytes",
        "let mut data=alloc::vec::Vec::<u8>::new();
         #[bounded(3)] for i in 0..n { data.push((i+17) as u8); }
         Bytes::from_slice(&e,&data)",
    );
    let (mut store, f) = run(p);
    for n in [3, 0, 2, 1] {
        store.data_mut().bytes.clear();
        assert_eq!(f.call(&mut store, u32val(n)).unwrap(), 72);
        assert_eq!(store.data().bytes, [[17, 18, 19][..n as usize].to_vec()]);
    }
    store.data_mut().bytes.clear();
    assert!(f.call(&mut store, u32val(4)).is_err());
    assert!(store.data().bytes.is_empty());
}

#[test]
fn inspecting_the_same_byte_view_before_return_cannot_compact_the_input() {
    let p = source(
        "Bytes",
        r#"let data=n.to_be_bytes();
           let text=str::from_utf8(&data).unwrap_or("").to_uppercase();
           let len=Bytes::from_slice(&e,text.as_bytes()).len();
           assert!(len==text.len() as u32);
           Bytes::from_slice(&e,text.as_bytes())"#,
    );
    let (mut store, f) = run(p);
    for input in [*b"abcd", *b"a\xC3\x9Fb", [0xff; 4], [0, b'A', 0, b'b']] {
        let expected = std::str::from_utf8(&input).unwrap_or("").to_uppercase();
        store.data_mut().bytes.clear();
        let n = u32::from_be_bytes(input);
        assert_eq!(f.call(&mut store, u32val(i64::from(n))).unwrap(), 72);
        assert_eq!(store.data().bytes, [expected.into_bytes()]);
    }
}

#[test]
fn a_byte_pop_shortens_the_view_and_leaves_a_snapshot_intact() {
    let p = source(
        "(Bytes,Bytes)",
        "let mut live=alloc::vec![1u8,2,n as u8];
         let frozen=live.clone();
         live.pop();
         live[0]=n as u8;
         (Bytes::from_slice(&e,&live),Bytes::from_slice(&e,&frozen))",
    );
    let (mut store, f) = run(p);
    for n in [0, 255, 7] {
        *store.data_mut() = Trace::default();
        assert_eq!(f.call(&mut store, u32val(n)).unwrap(), (2i64 << 32) | 75);
        assert_eq!(store.data().tuple, [72, (1i64 << 32) | 72]);
        assert_eq!(store.data().bytes, [vec![n as u8, 2], vec![1, 2, n as u8]]);
    }
}

#[test]
fn pops_check_empty_and_keep_the_exact_private_interval() {
    let p = source("u32", "n");
    for (name, skip) in [("vec_pop_front", 8), ("vec_pop_back", 0), ("bytes_pop", 0)] {
        let mut pool = Pool::default();
        let mut layout = Layout::default();
        let mut body = Body::new(&mut pool, &mut layout, &p.defs, 1);
        let t = if name == "bytes_pop" {
            Ty::Bytes
        } else {
            Ty::Vec(Box::new(Ty::U32))
        };
        body.buffer(&Call {
            op: Op::Host(name.into()),
            args: vec![t.clone()],
            ret: t,
        })
        .unwrap();
        let mut ty = w::TypeSection::new();
        ty.ty().function([I64], [I64]);
        let mut funcs = w::FunctionSection::new();
        funcs.function(0);
        let mut exports = w::ExportSection::new();
        exports.export("pop", w::ExportKind::Func, 0);
        let mut code = w::CodeSection::new();
        let mut f = w::Function::new([]);
        for op in body.code.ops {
            f.instruction(&op);
        }
        code.function(f.instruction(&I::End));
        let mut wasm = w::Module::new();
        wasm.section(&ty)
            .section(&funcs)
            .section(&exports)
            .section(&code);
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm.finish()[..]).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let f = instance.get_typed_func::<i64, i64>(&store, "pop").unwrap();
        for ptr in [0, 80, 65520] {
            assert!(f.call(&mut store, ptr).is_err());
            for len in [1, 2] {
                assert_eq!(
                    f.call(&mut store, len << 32 | ptr).unwrap(),
                    ((len - 1) << 32) | (ptr + skip)
                );
            }
        }
    }
}

#[test]
fn flatten_keeps_nonempty_byte_rows_in_separate_private_slots() {
    let p = source(
        "Bytes",
        "let rows=alloc::vec::Vec::from([[n as u8,255],[1,3]]);
         let joined=#[bounded(2)] rows.into_flattened();
         Bytes::from_slice(&e,&joined)",
    );
    let (mut store, f) = run(p);
    for n in [0, 255, 277] {
        store.data_mut().bytes.clear();
        f.call(&mut store, u32val(n)).unwrap();
        assert_eq!(store.data().bytes, [vec![n as u8, 255, 1, 3]]);
    }
    let empty = source(
        "u32",
        "let rows=alloc::vec![[n as u8;0]]; rows.len() as u32",
    );
    assert!(!Space::plans(&empty)[0].enabled);
}

#[test]
fn a_mutated_leaked_byte_slice_is_copied_only_at_return() {
    let p = source(
        "Bytes",
        "let payload=alloc::vec![n as u8,2u8,3u8]; let row=payload.leak();
         row.swap(0,1); row[0]=row[0].wrapping_add(1);
         Bytes::from_slice(&e,row)",
    );
    let (mut store, f) = run(p);
    for n in [0, 255, 277] {
        store.data_mut().bytes.clear();
        f.call(&mut store, u32val(n)).unwrap();
        assert_eq!(store.data().bytes, [vec![3, n as u8, 3]]);
    }
}

#[test]
fn splice_preserves_live_length_and_invalid_index_traps_before_publication() {
    let p = source(
        "Bytes",
        "let mut row=alloc::vec![1u8,2,3]; row.insert(n as usize,255);
         row[0]=row[0].wrapping_add(1); Bytes::from_slice(&e,&row)",
    );
    let (mut store, f) = run(p);
    for n in [0, 1, 3] {
        let mut expected = vec![1u8, 2, 3];
        expected.insert(n as usize, 255);
        expected[0] = expected[0].wrapping_add(1);
        store.data_mut().bytes.clear();
        assert_eq!(f.call(&mut store, u32val(n)).unwrap(), 72);
        assert_eq!(store.data().bytes, [expected]);
    }
    store.data_mut().bytes.clear();
    for n in [4, i64::from(u32::MAX)] {
        assert!(f.call(&mut store, u32val(n)).is_err());
        assert!(store.data().bytes.is_empty());
    }
}

#[test]
fn terminal_tuple_copies_overlapping_views_in_field_order() {
    let p = source(
        "(Bytes,Bytes,u32,Bytes)",
        "let mut row=alloc::vec![1u8,2,3,4,5,6,7,8,9]; row.push(n as u8);
         (Bytes::from_slice(&e,&row), Bytes::from_slice(&e,&row[2..]),
          row.len() as u32, Bytes::from_slice(&e,&row))",
    );
    let space = &Space::plans(&p)[0];
    let &(start, words) = space.offsets.back().unwrap();
    assert_eq!(words, 2);
    assert!(space
        .offsets
        .iter()
        .rev()
        .skip(1)
        .all(|&(a, n)| a + n * 8 <= start));
    let (mut store, f) = run(p);
    assert_eq!(f.call(&mut store, u32val(511)).unwrap(), 3i64 << 32 | 75);
    let row = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 255];
    assert_eq!(store.data().bytes, [row.clone(), row[2..].to_vec(), row]);
    assert_eq!(
        store.data().tuple,
        [72, 1 << 32 | 72, u32val(10), 2 << 32 | 72]
    );
}

#[test]
fn edited_fixed_arrays_export_exact_bytes_and_do_not_alias_a_sibling_result() {
    let body = "let mut bytes=[0u8;4]; bytes[2]=n as u8; bytes[3]=7; ";
    for pair in [false, true] {
        let (ty, tail) = if pair {
            (
                "(BytesN<4>,BytesN<4>)",
                "(BytesN::from_array(&e,&bytes),BytesN::from_array(&e,&bytes))",
            )
        } else {
            ("BytesN<4>", "BytesN::from_array(&e,&bytes)")
        };
        let p = source(ty, &format!("{body}{tail}"));
        let (mut store, func) = run(p);
        let result = func.call(&mut store, u32val(0x123)).unwrap();
        assert_eq!(store.data().bytes[0], [0, 0, 0x23, 7]);
        if pair {
            assert_eq!(store.data().bytes[1], [0, 0, 0x23, 7]);
            assert_eq!(store.data().tuple, [72, (1i64 << 32) | 72]);
            assert_eq!(result, (2i64 << 32) | 75);
        } else {
            assert_eq!(result, 72);
        }
    }
    // The second conversion below includes a checked BytesN -> Bytes
    // adapter. It needs a real host handle before the public tuple.
    let intermediate = source(
        "(BytesN<4>,Bytes)",
        &format!("{body}(BytesN::from_array(&e,&bytes),Bytes::from_slice(&e,&bytes))"),
    );
    assert!(!Space::plans(&intermediate)[0].enabled);
}

#[test]
fn only_a_fixed_array_of_identical_extent_can_supply_the_final_byte_view() {
    let result = Ty::BytesN(4);
    let mut c = Call {
        op: Op::Representation,
        args: vec![Ty::Array(Box::new(Ty::U8), 4)],
        ret: result.clone(),
    };
    assert!(view(&c));
    c.args = vec![Ty::Array(Box::new(Ty::U8), 5)];
    assert!(!view(&c));
    c.args = vec![Ty::Array(Box::new(Ty::I8), 4)];
    assert!(!view(&c));
    c.ret = Ty::Bytes;
    assert!(!view(&c));
}

#[test]
fn observers_boundaries_and_unchanged_literals_keep_their_sdk_operations() {
    let data = "let mut v=alloc::vec![1u8,2]; v.push(n as u8);";
    for (result, tail) in [
        (
            "Bytes",
            "if n==0 { return Bytes::from_slice(&e,&v); } Bytes::from_slice(&e,&v)",
        ),
        (
            "Bytes",
            "while v.len()<5 { v.push(1); } Bytes::from_slice(&e,&v)",
        ),
        ("(Bytes,u64)", "(Bytes::from_slice(&e,&v),n as u64)"),
        (
            "(Bytes,u32)",
            "let b=Bytes::from_slice(&e,&v); (b.clone(),b.len())",
        ),
    ] {
        let p = source(result, &format!("{data}{tail}"));
        assert!(!Space::plans(&p)[0].enabled, "{tail}");
    }
    let unchanged = source("Bytes", "let v=alloc::vec![1u8,2];Bytes::from_slice(&e,&v)");
    assert!(!Space::plans(&unchanged)[0].enabled);
    let observed = source(
        "Bytes",
        &format!(
            "{data}let b=Bytes::from_slice(&e,&v);
         v.push(b.to_val().get_payload() as u8); Bytes::from_slice(&e,&v)"
        ),
    );
    let plan = &Space::plans(&observed)[0];
    assert!(plan.observes_handles && !plan.enabled);
}

#[test]
fn identical_branch_tails_are_not_method_exits() {
    let mut p = source(
        "Bytes",
        "let mut row=alloc::vec![5u8,4]; row.push(n as u8); Bytes::from_slice(&e,&row)",
    );
    assert!(Space::plans(&p)[0].enabled);
    let code = &mut p.methods[0].code;
    let start = code
        .iter()
        .rposition(|s| matches!(s, Step::Get(_)))
        .unwrap();
    let tail = code.split_off(start);
    let mut tested = Expr::literal(Ty::Bool, 1).code;
    tested.push(Step::If(tail.clone(), tail.clone()));
    code.push(Step::Block(tested));
    code.push(Step::Drop);
    code.extend(tail);
    assert!(!Space::plans(&p)[0].enabled);
}
