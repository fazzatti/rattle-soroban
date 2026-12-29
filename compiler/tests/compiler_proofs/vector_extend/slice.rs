//! Bind the induction to the emitted loop and separately execute its
//! surrounding method. The host owns the contents of persistent vectors.
//! A successful push preserves the previous prefix and adds one word.
use super::*;
use wasmparser::{BlockType, Operator as W, Parser, Payload};
use z3::{ast::Array, Sort};

fn reused_array(comparison: &str, branch: &str) -> Bool {
    // A real guest handle comparison distinguishes constructing twice
    // from merely retyping the same backing object. Both words are live
    // at the join and either one can become the return value.
    // The private call returns a materialized array. This deliberately
    // covers the fallback as well as the local captures in snapshots.rs.
    let bytes = artifact(&format!(
        r#"#![no_std]
         fn values(a:u32,b:u32)->[u32;2] {{ [a,b] }}
         #[contract] pub struct Kernel;
         #[contractimpl] impl Kernel {{
           pub fn run(e:Env,a:u32,b:u32,which:bool)->Vec<u32> reads {{}} {{
             let row=values(a,b);
             let first=Vec::from_array(&e,row);
             let second=Vec::from_array(&e,row);
             assert!({comparison});
             {branch}
           }}
         }}
    "#
    ));
    let module = Module::with_imports(&bytes, &[("v", "c", 3), ("v", "g", 2)]);
    let [a, b, which] = ["a", "b", "which"].map(|name| BV::new_const(name, 64));
    let select = which.eq(word(1));
    let valid = Bool::and(&[
        tagged(&a),
        tagged(&b),
        Bool::or(&[select.clone(), which.eq(word(0))]),
    ]);
    let input = handle("array");
    let replies = [
        Reply {
            import: 1,
            word: input.clone(),
            trap: Bool::new_const("pack failed"),
        },
        Reply {
            import: 0,
            word: handle("first"),
            trap: Bool::new_const("first failed"),
        },
        Reply {
            import: 0,
            word: handle("second"),
            trap: Bool::new_const("second failed"),
        },
    ];
    let (actual, events) = module.scripted("run", &[a.clone(), b.clone(), which], &replies);
    let first = Bool::and(&[valid.clone(), replies[0].trap.not()]);
    let second = Bool::and(&[first.clone(), replies[1].trap.not()]);
    let args = [input, pack(0), pack(2)];
    Bool::or(&[
        packed(&events[0], &valid, &a, &b),
        differs(&events[1], &first, &args),
        differs(&events[2], &second, &args),
        inequivalence(
            actual,
            Outcome {
                word: select.ite(&replies[1].word, &replies[2].word),
                trap: Bool::or(&[
                    second.not(),
                    replies[2].trap.clone(),
                    replies[1].word.eq(&replies[2].word),
                ]),
            },
        ),
    ])
}

#[test]
fn repeated_array_construction_uses_independent_results_in_order() {
    let comparison = "!first.to_val().shallow_eq(&second.to_val())";
    let branch = "if which {first} else {second}";
    unsat(
        "two copies of one private array",
        reused_array(comparison, branch),
    );
    let swapped = reused_array(comparison, "if which {second} else {first}");
    assert_eq!(solver_for(swapped).check(), SatResult::Sat);
    // Do not assume host replies are distinct when checking the guard.
    let inverted = solver_for(reused_array(
        "first.to_val().shallow_eq(&second.to_val())",
        branch,
    ));
    inverted.assert(handle("first").eq(handle("second")));
    assert_eq!(inverted.check(), SatResult::Sat);
}

fn guest() -> Vec<u8> {
    compile(
        "dst:Vec<u32>,a:u32,b:u32",
        "Vec<u32>",
        "let src=[a,b]; let mut out=dst; out.extend_from_slice(&src); out",
    )
}

const IMPORTS: &[(&str, &str, usize)] =
    &[("v", "3", 1), ("v", "1", 2), ("v", "6", 2), ("v", "g", 2)];

struct Kernel {
    start: u64,
    stride: u64,
    signed: bool,
    test: usize,
    source: usize,
}

fn decode(bytes: &[u8]) -> Kernel {
    // Check the exact imported functions and signatures before assigning
    // meaning to an index. The only loop must be a closed two-input adapter.
    let _ = Module::with_imports(bytes, IMPORTS);
    let mut loops = vec![];
    for part in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = part.unwrap() {
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            if ops.iter().any(|(op, _)| matches!(op, W::Loop { .. })) {
                loops.push(ops);
            }
        }
    }
    let [ops]: [_; 1] = loops.try_into().unwrap();
    let get = |local_index| W::LocalGet { local_index };
    let set = |local_index| W::LocalSet { local_index };
    let call = |function_index| W::Call { function_index };
    let constant = |i: usize| match ops[i].0 {
        W::I64Const { value } => value,
        ref other => panic!("unexpected cursor operand: {other:?}"),
    };
    let start = constant(3);
    let stride = constant(17);
    let signed = matches!(ops[8].0, W::I64LtS);
    let expected = [
        get(1),
        call(0),
        set(2),
        W::I64Const { value: start },
        set(3),
        W::Loop {
            blockty: BlockType::Empty,
        },
        get(3),
        get(2),
        if signed { W::I64LtS } else { W::I64LtU },
        W::If {
            blockty: BlockType::Empty,
        },
        get(0),
        get(1),
        get(3),
        call(1),
        call(2),
        set(0),
        get(3),
        W::I64Const { value: stride },
        W::I64Add,
        set(3),
        W::Br { relative_depth: 1 },
        W::End,
        W::End,
        get(0),
        W::End,
    ];
    assert_eq!(ops.len(), expected.len());
    for ((actual, _), want) in ops.iter().zip(&expected) {
        assert_eq!(actual, want);
    }
    Kernel {
        start: start as u64,
        stride: stride as u64,
        signed,
        test: ops[8].1,
        source: ops[11].1,
    }
}

fn induction(k: &Kernel) -> Bool {
    // A 33-bit length can represent the sum of any two host lengths.
    let [base, count, cursor, probe] =
        ["base", "count", "cursor", "probe"].map(|s| BV::new_const(s, 32));
    let [total, n, i, j] = [&base, &count, &cursor, &probe].map(|v| v.zero_ext(1));
    let limit = u32v(u32::MAX).zero_ext(1);
    let one = u32v(1).zero_ext(1);
    let used = total.bvadd(&i);
    let valid_prefix = Bool::and(&[i.bvule(&n), used.bvule(&limit)]);
    let more = i.bvult(&n);
    let encoded = cursor.concat(u32v(4));
    let bound = count.concat(u32v(4));
    let visits = if k.signed {
        encoded.bvslt(&bound)
    } else {
        encoded.bvult(&bound)
    };
    let next = encoded.bvadd(word(k.stride));
    let after = next.extract(63, 32).zero_ext(1);
    let available = used.bvult(&limit);
    let fits = total.bvadd(&n).bvule(&limit);

    // At an arbitrary observed index the old destination is its initial
    // contents followed by source[0..i]. Appending source[i] establishes
    // that same invariant for every index of the new prefix.
    let source = Array::new_const("slice", &Sort::bitvector(33), &Sort::bitvector(64));
    let at = |position: &BV| source.select(position).as_bv().unwrap();
    let original = BV::new_const("original_at_probe", 64);
    let expected = j.bvult(&total).ite(&original, &at(&j.bvsub(&total)));
    let appended = j.eq(&used).ite(&at(&i), &expected);
    let advance = Bool::and(&[
        next.extract(31, 0).eq(u32v(4)),
        after.eq(i.bvadd(&one)),
        after.bvule(&n),
        n.bvsub(&after).bvult(n.bvsub(&i)),
        total.bvadd(&after).eq(used.bvadd(&one)),
        j.bvule(&used).implies(appended.eq(&expected)),
    ]);
    // The initial prefix is the unmodified destination. On the final
    // test no further index is read. The only possible length overflow
    // occurs on a push, never when the cursor reaches u32::MAX.
    Bool::or(&[
        word(k.start).ne(pack(0)),
        j.bvult(&total).implies(expected.eq(&original)).not(),
        valid_prefix
            .implies(Bool::and(&[
                more.eq(&visits),
                more.implies(fits.implies(&available)),
                Bool::and(&[more.clone(), available]).implies(advance),
                more.not().implies(Bool::and(&[i.eq(&n), fits])),
            ]))
            .not(),
    ])
}

#[test]
fn cursor_prefix_and_capacity_hold_up_to_the_maximum_u32_length() {
    let mut wasm = guest();
    let original = decode(&wasm);
    unsat(
        "SDK slice cursor, prefix and capacity",
        induction(&original),
    );
    // A signed comparison loses the upper half of the length domain.
    assert_eq!(wasm[original.test], 0x54);
    wasm[original.test] = 0x53;
    let failure = solver_for(induction(&decode(&wasm)));
    failure.assert(BV::new_const("count", 32).eq(u32v(u32::MAX)));
    failure.assert(BV::new_const("cursor", 32).eq(u32v(0)));
    assert_eq!(failure.check(), SatResult::Sat);
}

fn trace(bytes: &[u8]) -> (Bool, Vec<Bool>) {
    let module = Module::with_imports(bytes, IMPORTS);
    let [dst, a, b] = ["dst", "a", "b"].map(|s| BV::new_const(s, 64));
    let valid = Bool::and(&[dst.extract(31, 0).eq(u32v(75)), tagged(&a), tagged(&b)]);
    let source = handle("slice_handle");
    let mut replies = vec![
        Reply {
            import: 3,
            word: source.clone(),
            trap: Bool::new_const("packing failed"),
        },
        Reply {
            import: 0,
            word: pack(2),
            trap: Bool::new_const("length failed"),
        },
    ];
    for (i, item) in [a.clone(), b.clone(), word(2)].into_iter().enumerate() {
        replies.extend([
            Reply {
                import: 1,
                word: item,
                trap: Bool::new_const(format!("get {i} failed")),
            },
            Reply {
                import: 2,
                word: handle(&format!("pushed {i}")),
                trap: Bool::new_const(format!("push {i} failed")),
            },
        ]);
    }
    let (actual, events) = module.scripted("run", &[dst.clone(), a.clone(), b.clone()], &replies);
    let mut wrong = vec![packed(&events[0], &valid, &a, &b)];
    let mut live = valid;
    let mut failures = vec![];
    let mut result = dst;
    for index in 0..6 {
        let expected = match index {
            0 => vec![pack(0), pack(2)],
            1 => vec![source.clone()],
            2 | 4 => vec![source.clone(), pack(if index == 2 { 0 } else { 1 })],
            _ => vec![result.clone(), replies[index - 1].word.clone()],
        };
        wrong.push(differs(&events[index], &live, &expected));
        failures.push(Bool::and(&[
            live.clone(),
            replies[index].trap.clone(),
            actual.trap.clone(),
        ]));
        live = Bool::and(&[live, replies[index].trap.not()]);
        if index == 3 || index == 5 {
            result = replies[index].word.clone();
        }
    }
    // The interpreter visits both sides of the terminal guard. The
    // requests in that dead body must be disabled for every reply script.
    wrong.extend([events[6].enabled.clone(), events[7].enabled.clone()]);
    wrong.push(inequivalence(
        actual,
        Outcome {
            word: result,
            trap: live.not(),
        },
    ));
    (Bool::or(&wrong), failures)
}

#[test]
fn extension_preserves_each_request_and_stops_at_the_first_host_failure() {
    let mut binary = guest();
    let (wrong, failures) = trace(&binary);
    unsat("SDK slice request order, trap and result", wrong);
    for failure in failures {
        assert_eq!(solver_for(failure).check(), SatResult::Sat);
    }
    // Keep the signatures and all calls, but read from the accumulated
    // destination instead of the original source.
    let at = decode(&binary).source;
    assert_eq!(&binary[at..at + 2], &[0x20, 1]);
    binary[at + 1] = 0;
    assert_eq!(solver_for(trace(&binary).0).check(), SatResult::Sat);
}
