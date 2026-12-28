//! Observe each SDK vec_new_from_linear_memory at its actual call site.
//! The host can independently fail each request or return an opaque
//! vector handle. Neither user input nor the compiler's IR is trusted.
use super::*;
use wasm::{Event, Reply};
use wasm_encoder::{Encode, Instruction};
use wasmparser::Operator;
use z3::ast::Ast;

fn reply(name: &str) -> Reply {
    Reply {
        import: 0,
        word: BV::new_const(format!("{name}_object"), 32).concat(u32v(75)),
        trap: Bool::new_const(format!("{name}_failed")),
    }
}

fn disagreement(event: &Event, active: &Bool, expected: &[BV]) -> Bool {
    let [base, n] = event.args.as_slice() else {
        panic!("invalid v/g arity")
    };
    let start = base.extract(63, 32);
    let mut errors = vec![
        base.extract(31, 0).ne(u32v(4)),
        start.bvand(u32v(7)).ne(u32v(0)),
        start.bvugt(u32v(65536 - 8 * expected.len() as u32)),
        n.ne(word(((expected.len() as u64) << 32) | 4)),
    ];
    for (i, word) in expected.iter().enumerate() {
        let value = (0..8)
            .rev()
            .map(|j| {
                let at = start.bvadd(u32v(8 * i as u32 + j)).simplify();
                event.memory.select(&at).as_bv().unwrap()
            })
            .reduce(|high, low| high.concat(&low))
            .unwrap();
        errors.push(value.ne(word));
    }
    Bool::or(&[
        event.enabled.xor(active),
        Bool::and(&[active.clone(), Bool::or(&errors)]),
    ])
}

fn sorted_mismatch(bytes: &[u8], xs: &[BV; 2]) -> Bool {
    let module = Module::with_imports(bytes, &[("v", "g", 2)]);
    let host = reply("sorted");
    let (out, trace) = module.scripted("run", xs, std::slice::from_ref(&host));
    let [a, b] = xs;
    let ordered = a.extract(63, 32).bvule(b.extract(63, 32));
    Bool::or(&[
        disagreement(
            &trace[0],
            &valid(xs),
            &[ordered.ite(a, b), ordered.ite(b, a)],
        ),
        inequivalence(
            out,
            Outcome {
                word: host.word,
                trap: Bool::or(&[valid(xs).not(), host.trap]),
            },
        ),
    ])
}

fn replay(bytes: &[u8], [a, b]: [i64; 2]) -> Vec<u64> {
    use wasmi::{Caller, Engine, Linker, Store};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, None::<Vec<u64>>);
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            "v",
            "g",
            |mut caller: Caller<'_, Option<Vec<u64>>>, p: i64, n: i64| {
                assert_eq!(p as u32, 4);
                assert_eq!(n as u32, 4);
                let pos = (p as u64 >> 32) as usize;
                let count = (n as u64 >> 32) as usize;
                assert!(count <= 2 && pos.is_multiple_of(8));
                let mut data = [0u8; 16];
                let mem = caller.get_export("memory").unwrap().into_memory().unwrap();
                mem.read(&caller, pos, &mut data[..count * 8]).unwrap();
                let words = data[..count * 8]
                    .chunks_exact(8)
                    .map(|w| u64::from_le_bytes(w.try_into().unwrap()))
                    .collect();
                assert!(caller.data_mut().replace(words).is_none());
                (1i64 << 32) | 75
            },
        )
        .unwrap();
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, "run")
        .unwrap();
    assert_eq!(run.call(&mut store, (a, b)).unwrap(), (1i64 << 32) | 75);
    store.data_mut().take().unwrap()
}

#[test]
fn fixed_sort_materializes_once_and_a_shortened_request_changes_the_host_trace() {
    let mut bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]pub fn run(e:Env,a:u32,b:u32)->Vec<u32> reads {} {
    let mut row=[a,b];
    row.sort_unstable();
    Vec::from_array(&e,row)
}
"#,
    );
    let [a, b, _] = args();
    let xs = [a, b];
    require_unsat(
        "fixed sort has one canonical SDK exit",
        memory_solver_for(sorted_mismatch(&bytes, &xs)),
    );
    // Drop bit one of the length, turning a two-element request into
    // a legal but empty one. Its handle could still look well formed.
    let old = !0xffff_ffffi64;
    let mut expected = vec![];
    let mut wrong = vec![];
    Instruction::I64Const(old).encode(&mut expected);
    Instruction::I64Const(old ^ (1i64 << 33)).encode(&mut wrong);
    let original = bytes.clone();
    views::mutate_one(
        &mut bytes,
        |op| matches!(op,Operator::I64Const{value} if *value==old),
        &expected,
        &wrong,
    );
    let solver = memory_solver_for(Bool::and(&[
        valid(&xs),
        xs[0].bvugt(&xs[1]),
        reply("sorted").trap.not(),
        sorted_mismatch(&bytes, &xs),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    assert_eq!(replay(&original, input), [input[1] as u64, input[0] as u64]);
    assert!(replay(&bytes, input).is_empty());
}

#[test]
fn prefix_sort_passes_a_real_vector_and_the_exact_callback_count_to_the_tuple() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]pub fn run(e:Env,a:i32,b:i32,n:u32)->(Vec<i32>,u32)
reads {}
traps_if { n>2 }
{
    let mut row=[a,b];
    let mut calls=0u32;
    row[..n as usize].sort_unstable_by(|x,y|{calls+=1;y.cmp(x)});
    (Vec::from_array(&e,row),calls)
}
"#,
    );
    let module = Module::with_imports(&bytes, &[("v", "g", 2)]);
    let xs = args();
    let [a, b, n] = &xs;
    let len = n.extract(63, 32);
    let live = Bool::and(&[
        a.extract(31, 0).eq(u32v(5)),
        b.extract(31, 0).eq(u32v(5)),
        n.extract(31, 0).eq(u32v(4)),
        len.bvule(u32v(2)),
    ]);
    let sorted = len.eq(u32v(2));
    let swap = Bool::and(&[sorted.clone(), a.extract(63, 32).bvslt(b.extract(63, 32))]);
    let replies = [reply("row"), reply("pair")];
    let (out, trace) = module.scripted("run", &xs, &replies);
    let [row, pair] = replies;
    let next = Bool::and(&[live.clone(), row.trap.not()]);
    let calls = sorted.ite(&word((1 << 32) | 4), &word(4));
    require_unsat(
        "prefix array edits, SDK vector and tuple exits",
        memory_solver_for(Bool::or(&[
            disagreement(&trace[0], &live, &[swap.ite(b, a), swap.ite(a, b)]),
            disagreement(&trace[1], &next, &[row.word, calls]),
            inequivalence(
                out,
                Outcome {
                    word: pair.word,
                    trap: Bool::or(&[next.not(), pair.trap]),
                },
            ),
        ])),
    );
}

#[path = "vector/writeback.rs"]
mod writeback;
