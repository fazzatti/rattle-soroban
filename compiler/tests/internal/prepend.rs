use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Linker, Module, Store};
use wasmparser::{Operator, Parser, Payload};

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{bytes, contract, contractimpl, Bytes, Env};
#[contract] pub struct Format;
#[contractimpl] impl Format {
    pub fn run(e: Env, n: u32) -> Bytes {
        let mut prefix = bytes!(&e, 0x00ffee);
        let mut i = n;
        let mut suffix = Bytes::new(&e);
        #[bounded(16)]
        while i > 0 && suffix.len() < 17 {
            suffix.insert(0, (254 + i) as u8);
            i -= 1;
        }
        prefix.append(&suffix);
        prefix
    }
}"#;

fn plan(p: &Program) -> Vec<Space> {
    let mut spaces = Space::plans(p);
    Space::prepare_writebacks(p, &mut spaces);
    Space::plan_records(p, &mut spaces);
    Space::plan_packed(p, &mut spaces);
    Space::plan_prepend(p, &mut spaces);
    spaces
}

type Trace = Vec<Vec<u8>>;

fn bytes(mut c: Caller<'_, Trace>, at: i64, len: i64) -> i64 {
    let number = |n: i64| {
        assert_eq!(n as u32, 4);
        (n as u64 >> 32) as usize
    };
    let memory = c.get_export("memory").unwrap().into_memory().unwrap();
    let mut data = vec![0; number(len)];
    memory.read(&c, number(at), &mut data).unwrap();
    let handle = ((c.data().len() as i64) << 32) | 72;
    c.data_mut().push(data);
    handle
}

#[test]
fn one_host_suffix_per_append_and_no_write_after_the_last_permitted_iteration() {
    let mut p = crate::soroban::build(SOURCE).unwrap();
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let original = p.methods[0].code.clone();
        assert!(plan(&p)[0].prepend, "{original:?}");
        let wasm = emit(&p).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        // No SDK new, len or insert imports are provided. The prefix and
        // completed suffix are the only two transfers, even at capacity.
        linker.func_wrap("b", "3", bytes).unwrap();
        linker
            .func_wrap("b", "e", |c: Caller<'_, Trace>, left: i64, right: i64| {
                assert_eq!((left, right), (72, (1 << 32) | 72));
                assert_eq!(c.data().len(), 2);
                (2i64 << 32) | 72
            })
            .unwrap();
        let mut store = Store::new(&engine, Trace::new());
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = vm.get_typed_func::<i64, i64>(&store, "run").unwrap();
        for n in [16i64, 0, 1, 2, 9, 17, 3] {
            store.data_mut().clear();
            let result = run.call(&mut store, (n << 32) | 4);
            assert_eq!(store.data()[0], [0, 255, 238]);
            if n == 17 {
                assert!(result.is_err());
                assert_eq!(store.data().len(), 1);
            } else {
                assert_eq!(result.unwrap(), (2i64 << 32) | 72);
                let expected: Vec<u8> = (1..=n).map(|i| (254 + i) as u8).collect();
                assert_eq!(store.data()[1], expected);
            }
        }
        let at = Parser::new(0)
            .parse_all(&wasm)
            .find_map(|item| {
                let Payload::CodeSectionEntry(body) = item.unwrap() else {
                    return None;
                };
                body.get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                    .find_map(|item| {
                        let (op, at) = item.unwrap();
                        matches!(op, Operator::I64Store8 { .. }).then_some(at)
                    })
            })
            .unwrap();
        let mut changed = wasm.clone();
        changed[at] = 0x3d; // i64.store16, same operands but writes one byte too far
        assert!(lift::decode(&mut p, &changed).is_err());
        lift::decode(&mut p, &wasm).unwrap();
        assert_eq!(p.methods[0].code, original);
        frontend::constants::simplify(&mut p);
    }
}

#[test]
fn checked_uri_keeps_the_original_proof_operations_and_storage_calls() {
    let mut p = crate::soroban::build(include_str!("../../../examples/collectible/collectible.rt"))
        .unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let i = p
        .methods
        .iter()
        .position(|m| m.name == "token_uri")
        .unwrap();
    let code = p.methods[i].code.clone();
    let spaces = plan(&p);
    assert!(spaces[i].prepend, "{code:?}");
    assert_eq!(spaces[i].bytes(), 0);
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(
        layout
            .helpers
            .iter()
            .filter(|h| matches!(h, Helper::Prepend(_)))
            .count(),
        4
    );
    lift::decode(&mut p, &wasm).unwrap();
    assert_eq!(p.methods[i].code, code);
}

#[test]
fn escapes_overlapping_transfers_and_an_observable_layout_keep_sdk_objects() {
    let mut p = crate::soroban::build(SOURCE).unwrap();
    let m = &p.methods[0];
    let i = m
        .code
        .iter()
        .position(|s| matches!(s, Step::Bounded(..)))
        .unwrap();
    let Step::Set(slot) = m.code[i - 1] else {
        panic!()
    };
    let create = m.code[i - 2].clone();
    let mut alias = m.clone();
    alias
        .code
        .push(Step::Block(vec![Step::If(vec![], vec![Step::Get(slot)])]));
    assert!(!candidate(&p, &alias));
    alias.code.pop();
    alias.code.insert(0, create);
    assert!(!candidate(&p, &alias));
    let mut clobber = m.clone();
    clobber.code.insert(i + 2, Step::Invoke("another".into()));
    assert!(!candidate(&p, &clobber));
    let mut overlap = m.clone();
    overlap.code[i + 2] = Step::Get(slot);
    assert!(!candidate(&p, &overlap));
    let mut large = m.clone();
    let Step::Bounded(_, _, cap) = &mut large.code[i] else {
        panic!()
    };
    *cap += 1;
    assert!(!candidate(&p, &large));
    let mut guarded = plan(&p);
    guarded[0].observes_handles = true;
    Space::plan_prepend(&p, &mut guarded);
    assert!(!guarded[0].prepend);
    p.methods[0].code.push(Step::Call(Call {
        op: Op::ExplicitHost("bytes_copy_to_linear_memory".into()),
        args: vec![],
        ret: Ty::Void,
    }));
    assert!(!plan(&p)[0].prepend);
    let cold = SOURCE
        .replace("n: u32", "n: u32, input: Bytes")
        .replace("bytes!(&e, 0x00ffee)", "input");
    assert!(!plan(&crate::soroban::build(&cold).unwrap())[0].prepend);
}

#[test]
fn scalar_inputs_cannot_consume_the_pending_insert_or_call_the_host() {
    let x = Expr::literal(Ty::U32, 1).code.remove(0);
    let add = Step::Call(Call {
        op: Op::Arithmetic("+".into()),
        args: vec![Ty::U32, Ty::U32],
        ret: Ty::U32,
    });
    let allowed = |code: &[Step]| scalar(code, &[], None, Ty::U32);
    // The pending receiver and index belong to the surrounding insert.
    assert!(allowed(&[x.clone(), x.clone(), add.clone()]));
    assert!(!allowed(&[x, add]));
    let sequence = Step::Call(Call {
        op: Op::Host("get_ledger_sequence".into()),
        args: vec![],
        ret: Ty::U32,
    });
    assert!(!allowed(&[sequence]));
}

#[test]
fn require_a_zero_index_a_widened_byte_and_a_single_non_escaping_update() {
    let p = crate::soroban::build(SOURCE).unwrap();
    let m = &p.methods[0];
    let i = m
        .code
        .iter()
        .position(|s| matches!(s, Step::Bounded(..)))
        .unwrap();
    let Step::Set(slot) = m.code[i - 1] else {
        panic!()
    };
    let Step::Bounded(_, body, _) = &m.code[i] else {
        panic!()
    };
    let valid = |code: &[Step]| iteration(code, &m.locals, slot);
    assert!(valid(body));
    assert!(!valid(&[]));
    assert!(!valid(&body[..2]));
    let at = body
        .iter()
        .position(|s| matches!(s, Step::Call(c) if operation(c)))
        .unwrap();
    assert!(!valid(&body[..=at]));
    let mut bad = body.clone();
    bad[1] = Expr::literal(Ty::U32, 1).code.remove(0);
    assert!(!valid(&bad));
    let mut bad = body.clone();
    bad[at - 1] = Expr::literal(Ty::U32, 256).code.remove(0);
    assert!(!valid(&bad));
    let mut bad = body.clone();
    bad.insert(2, Step::Drop);
    assert!(!valid(&bad));
    let mut bad = body.clone();
    bad.insert(at + 2, Step::Get(slot));
    assert!(!valid(&bad));
    assert!(!scalar(&[Step::Get(slot)], &m.locals, Some(slot), Ty::Bool));
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut b = Body::new(&mut pool, &mut layout, &p.defs, 0);
    let Step::Call(literal) = &body[1] else {
        panic!()
    };
    assert!(b.prepend_bytes(literal).is_err());
}
