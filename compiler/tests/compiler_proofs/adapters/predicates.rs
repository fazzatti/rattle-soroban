//! Decoded i64 comparisons in branch position must agree with the
//! underlying 32-bit Rust values. Every invalid argument word must trap.
use super::*;

fn inputs(signed: bool) -> ([BV; 2], Bool) {
    let words = ["lhs", "rhs"].map(|n| BV::new_const(n, 64));
    let tag = u32v(if signed { 5 } else { 4 });
    let valid = Bool::and(&words.each_ref().map(|x| x.extract(31, 0).eq(&tag)));
    (words, valid)
}

#[test]
fn all_relations_branch_on_native_predicates_with_the_correct_signedness() {
    for signed in [false, true] {
        let (words, valid) = inputs(signed);
        let [a, b] = words.each_ref().map(|x| x.extract(63, 32));
        let ty = if signed { "i32" } else { "u32" };
        let unsigned = u8::from(!signed);
        for (op, opcode, holds) in [
            ("==", 0x51, a.eq(&b)),
            ("!=", 0x52, a.ne(&b)),
            (
                "<",
                0x53 + unsigned,
                if signed { a.bvslt(&b) } else { a.bvult(&b) },
            ),
            (
                ">",
                0x55 + unsigned,
                if signed { a.bvsgt(&b) } else { a.bvugt(&b) },
            ),
            (
                "<=",
                0x57 + unsigned,
                if signed { a.bvsle(&b) } else { a.bvule(&b) },
            ),
            (
                ">=",
                0x59 + unsigned,
                if signed { a.bvsge(&b) } else { a.bvuge(&b) },
            ),
        ] {
            let source = format!(
                r#"#![dialect(Rust)]
                #![soroban]
                #[contract] pub fn run(x:{ty}, y:{ty})->u32 reads {{}} {{
                    if x {op} y {{ 17u32 }} else {{ 23u32 }}
                }}"#
            );
            let bytes = artifact(&source);
            let module = Module::parse(&bytes);
            let ops = body(&module, module.exports["run"]);
            let at = unique(ops.windows(2).filter_map(|pair| match pair {
                [(_, at), (Op::If { .. }, _)] if bytes[*at] == opcode => Some(*at),
                _ => None,
            }));
            let wrong = |m: &Module<'_>| {
                inequivalence(
                    m.run("run", &words),
                    Outcome {
                        word: holds.ite(&word((17 << 32) | 4), &word((23 << 32) | 4)),
                        trap: valid.not(),
                    },
                )
            };
            unsat(&format!("{ty} {op} in a conditional"), wrong(&module));
            if op == "<" {
                // Preserve all tags, operand order and branch structure.
                // Change only whether the top bit determines the sign.
                let mut mutant = bytes.clone();
                mutant[at] = if signed { 0x54 } else { 0x53 };
                let sample = witness(wrong(&Module::parse(&mutant)), valid.clone(), &words);
                assert_ne!(sample[0] >> 63, sample[1] >> 63);
                assert_ne!(
                    replay(&bytes, "run", &sample),
                    replay(&mutant, "run", &sample)
                );
            }
        }
    }
}

#[test]
fn a_hot_comparator_needs_no_out_of_line_body_and_still_returns_a_word_as_data() {
    let updates = "if a < b { n = n.wrapping_add(1); }".repeat(24);
    let source = format!(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub struct Counters;
        #[contractimpl] impl Counters {{
            pub fn count(a:u32,b:u32)->u32 reads {{}} {{
                let mut n = 0u32;
                {updates}
                n
            }}
            pub fn value(a:u32,b:u32)->bool reads {{}} {{ a < b }}
            pub fn saved(a:u32,b:u32)->bool reads {{}} {{
                let less = a < b;
                if less {{ true }} else {{ false }}
            }}
        }}"#
    );
    let bytes = artifact(&source);
    let module = Module::parse(&bytes);
    let count = body(&module, module.exports["count"]);
    assert_eq!(
        count
            .windows(2)
            .filter(|pair| matches!(pair, [(Op::I64LtU, _), (Op::If { .. }, _)]))
            .count(),
        24
    );
    for i in 0..module.functions.len() {
        assert!(!matches!(
            body(&module, i).as_slice(),
            [
                (Op::LocalGet { local_index: 0 }, _),
                (Op::LocalGet { local_index: 1 }, _),
                (Op::I64LtU, _),
                (Op::I64ExtendI32U, _),
                (Op::End, _)
            ]
        ));
    }
    let (xs, valid) = inputs(false);
    let less = xs[0].extract(63, 32).bvult(xs[1].extract(63, 32));
    for (name, answer) in [
        ("count", less.ite(&word((24 << 32) | 4), &word(4))),
        ("value", flag(less.clone(), 64)),
        ("saved", flag(less, 64)),
    ] {
        unsat(
            name,
            inequivalence(
                module.run(name, &xs),
                Outcome {
                    word: answer,
                    trap: valid.not(),
                },
            ),
        );
    }
}

#[test]
fn a_trapping_operand_is_eager_but_an_unselected_arm_is_not_executed() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub struct Guard;
        #[contractimpl] impl Guard {
            pub fn before(a:u32,b:u32)->u32 reads {} {
                if a / b < 3u32 { a } else { b }
            }
            pub fn after(a:u32,b:u32)->u32 reads {} {
                if b == 0 { a } else { a / b }
            }
        }"#,
    );
    let module = Module::parse(&bytes);
    let (xs, valid) = inputs(false);
    let [a, b] = xs.each_ref().map(|x| x.extract(63, 32));
    let zero = b.eq(u32v(0));
    let quotient = quotient(&a, &b);
    let before = Outcome {
        word: quotient.bvult(u32v(3)).ite(&xs[0], &xs[1]),
        trap: Bool::or(&[valid.not(), zero.clone()]),
    };
    let after = Outcome {
        word: zero.ite(&xs[0], &quotient.concat(u32v(4))),
        trap: valid.not(),
    };
    unsat(
        "trapping predicate operand",
        inequivalence(module.run("before", &xs), before),
    );
    unsat(
        "only the selected arm runs",
        inequivalence(module.run("after", &xs), after),
    );
}

#[test]
fn discarded_assertions_trap_on_the_exact_complement_of_the_native_relation() {
    for signed in [false, true] {
        let (words, valid) = inputs(signed);
        let [a, b] = words.each_ref().map(|v| v.extract(63, 32));
        let ty = if signed { "i32" } else { "u32" };
        let u = u8::from(!signed);
        let lt = if signed { a.bvslt(&b) } else { a.bvult(&b) };
        let gt = if signed { a.bvsgt(&b) } else { a.bvugt(&b) };
        for (op, reject, holds) in [
            ("==", 0x52, a.eq(&b)),
            ("!=", 0x51, a.ne(&b)),
            (">=", 0x53 + u, lt.not()),
            ("<=", 0x55 + u, gt.not()),
            ("<", 0x59 + u, lt),
            (">", 0x57 + u, gt),
        ] {
            let wasm = crate::compile(
                &format!("a:{ty},b:{ty}"),
                ty,
                &format!("assert!(a {op} b);a"),
            );
            let module = Module::parse(&wasm);
            let ops = body(&module, module.exports["run"]);
            let at = unique(ops.windows(4).filter_map(|seq| match seq {
                [(_, at), (Op::If { .. }, _), (Op::Unreachable, _), (Op::End, _)]
                    if wasm[*at] == reject =>
                {
                    Some(*at)
                }
                _ => None,
            }));
            let wrong = |m: &Module<'_>| {
                inequivalence(
                    m.run("run", &words),
                    Outcome {
                        word: words[0].clone(),
                        trap: Bool::or(&[valid.not(), holds.not()]),
                    },
                )
            };
            unsat(&format!("{ty} {op} rejects the complement"), wrong(&module));
            if op == "<" {
                // A strictly greater rejection lets equality through.
                let mut weak = wasm.clone();
                weak[at] = 0x55 + u;
                let sample = witness(wrong(&Module::parse(&weak)), valid.clone(), &words);
                assert_eq!(sample[0], sample[1]);
                let invoke = |bytes: &[u8]| {
                    let engine = wasmi::Engine::default();
                    let module = wasmi::Module::new(&engine, bytes).unwrap();
                    let mut store = wasmi::Store::new(&engine, ());
                    let instance = wasmi::Linker::new(&engine)
                        .instantiate_and_start(&mut store, &module)
                        .unwrap();
                    instance
                        .get_typed_func::<(i64, i64), i64>(&store, "run")
                        .unwrap()
                        .call(&mut store, (sample[0] as i64, sample[1] as i64))
                };
                assert!(invoke(&wasm).is_err());
                assert_eq!(invoke(&weak).unwrap(), sample[0] as i64);
            }
        }
    }
}
