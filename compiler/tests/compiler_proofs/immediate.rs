//! Scalar expressions folded after source projection. Check the numeric
//! results, effect ordering and original failure guards on real Wasm. No
//! constant evaluator, helper metadata or lifted steps enter the oracle.
use super::*;
use ledger::mismatch;
use wasm::Reply;
use wasm_encoder::{Encode, Instruction};
use wasmparser::{Operator, Parser, Payload};

fn tagged(n: u32, tag: u64) -> u64 {
    (u64::from(n) << 32) | tag
}

// A matching data segment or spec constant cannot satisfy this test.
// We only accept an actual i64.const in a function body.
fn sites(bytes: &[u8], expected: u64) -> Vec<usize> {
    let mut found = vec![];
    for section in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = section.unwrap() {
            for instruction in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (op, offset) = instruction.unwrap();
                if matches!(op, Operator::I64Const {value} if value as u64 == expected) {
                    found.push(offset);
                }
            }
        }
    }
    found
}

#[test]
fn immediate_narrow_arithmetic_agrees_with_rust_and_keeps_the_input_check() {
    // Only 32-bit carriers cross the ABI. Casts, signed shifts, conversion
    // and wrapping all occur at the guest's declared intermediate widths.
    let x = BV::new_const("scalar_input", 64);
    let zero = x.extract(63, 32).eq(u32v(0));
    for (source, tag, n) in [
        (
            "let a=250u8; let b=a.wrapping_add(17u8); u32::from(b)",
            4,
            u32::from(250u8.wrapping_add(17)),
        ),
        (
            "let a=91u16; let b=a.wrapping_sub(65000u16); b as u32",
            4,
            u32::from(91u16.wrapping_sub(65000)),
        ),
        (
            "let a=4000000003u32; let b=a.wrapping_mul(5u32); b ^ (1u32<<31u32)",
            4,
            4_000_000_003u32.wrapping_mul(5) ^ (1u32 << 31),
        ),
        (
            "let a=127i8; let b=a.wrapping_add(1i8); i32::from(b>>3u32)",
            5,
            i32::from(127i8.wrapping_add(1) >> 3) as u32,
        ),
        (
            "let a=30000i16; let b=a.wrapping_mul(3i16); b.wrapping_sub(a) as i32",
            5,
            i32::from(30000i16.wrapping_mul(3).wrapping_sub(30000)) as u32,
        ),
        (
            "let a=2147483647i32; let b=a.wrapping_add(2i32); b/7i32",
            5,
            (i32::MAX.wrapping_add(2) / 7) as u32,
        ),
        (
            "let a=135u8 as i8; let b=a%7i8; b as i32",
            5,
            i32::from(135u8 as i8 % 7) as u32,
        ),
    ] {
        let ty = if tag == 4 { "u32" } else { "i32" };
        let bytes = compile(
            &format!("n:{ty}"),
            ty,
            &format!("if n==0 {{ {source} }} else {{ n }}"),
        );
        let literal = tagged(n, tag);
        assert!(
            !sites(&bytes, literal).is_empty(),
            "expected folded {source}"
        );
        prove(
            source,
            &bytes,
            std::slice::from_ref(&x),
            Outcome {
                word: zero.ite(&word(literal), &x),
                trap: x.extract(31, 0).ne(u32v(tag as u32)),
            },
        );
    }
}

#[test]
fn repeated_writes_and_joined_branches_do_not_leak_single_assignment_facts() {
    let bytes = compile(
        "n:u32",
        "u32",
        r#"
        let a=252u8 as i8;
        let positive=a>1i8;
        let negative=a<1i8;
        let mut acc=7u32;
        if n==0 {acc=11u32;}
        for i in 0..3 {
            let step=if positive!=negative { 2u32*3u32 } else { 7u32 };
            acc+=step;
        }
        acc*3u32
    "#,
    );
    let x = BV::new_const("joined", 64);
    let first = x.extract(63, 32).eq(u32v(0)).ite(&u32v(11), &u32v(7));
    prove(
        "mutable local after branch and bounded loop",
        &bytes,
        std::slice::from_ref(&x),
        Outcome {
            word: pack(&first.bvadd(u32v(3 * 6)).bvmul(u32v(3))),
            trap: u32_tag(&x).not(),
        },
    );
}

#[test]
fn checked_overflow_uses_the_option_sentinel_after_a_fold() {
    let bytes = compile(
        "n:u32",
        "Option<u32>",
        r#"
        let half=2147483648u32;
        let full=half+(half-1u32);
        if n==0 { full.checked_add(1u32) } else { full.checked_sub(1u32) }
    "#,
    );
    let x = BV::new_const("option_input", 64);
    let active = x.extract(63, 32).eq(u32v(0));
    prove(
        "checked_add returns None, checked_sub returns the previous value",
        &bytes,
        std::slice::from_ref(&x),
        Outcome {
            word: active.ite(&word(2), &word(tagged(u32::MAX - 1, 4))),
            trap: u32_tag(&x).not(),
        },
    );
}

#[test]
fn failed_constant_operations_still_trap_exactly_on_the_taken_arm() {
    let x = BV::new_const("failure_input", 64);
    let fail = x.extract(63, 32).eq(u32v(7));
    for expr in [
        "let x=u32::MAX; let _=x+1u32;",
        "let x=0u32; let _=x-1u32;",
        "let x=200i16; let _=x*190i16;",
        "let d=0u32; let _=42u32/d;",
        "let d=0u32; let _=42u32%d;",
        "let m=i32::MIN; let d=-1i32; let _=m/d;",
        "let m=i8::MIN; let d=-1i8; let _=m%d;",
        "let k=8u32; let _=1u8<<k;",
        "let k=32u32; let _=1i32>>k;",
        "let x=255u8; let _=x.checked_add(1u8).unwrap();",
    ] {
        let source = format!("let safe=17u32*19u32; if n==7 {{ {expr} }} safe");
        let bytes = compile("n:u32", "u32", &source);
        prove(
            expr,
            &bytes,
            std::slice::from_ref(&x),
            Outcome {
                word: word(tagged(17 * 19, 4)),
                trap: Bool::or(&[u32_tag(&x).not(), fail.clone()]),
            },
        );
    }
}

#[test]
fn folded_payloads_and_an_intervening_failure_preserve_both_storage_requests() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
#[contract] pub struct State;
#[contractimpl] impl State {
    pub fn run(e:Env,n:u32)->u32
    modifies { persistent[n], temporary[n] }
    traps_if { n==7 }
    {
        let amount=13u32*17u32;
        e.storage().persistent().set(&n,&amount);
        if n==7 {let limit=255u8; let _=limit+1u8;}
        let next=amount+9u32;
        e.storage().temporary().set(&n,&next);
        next
    }
}"#,
    );
    let module = Module::with_imports(&bytes, &[("l", "_", 3)]);
    let x = BV::new_const("storage_key", 64);
    let valid = u32_tag(&x);
    let first = Bool::new_const("first_write_fails");
    let second = Bool::new_const("second_write_fails");
    let local = x.extract(63, 32).eq(u32v(7));
    let later = Bool::and(&[valid.clone(), first.not(), local.not()]);
    let (out, trace) = module.scripted(
        "run",
        std::slice::from_ref(&x),
        &[&first, &second].map(|trap| Reply {
            import: 0,
            word: word(2),
            trap: trap.clone(),
        }),
    );
    let amount = word(tagged(13 * 17, 4));
    let next = word(tagged(13 * 17 + 9, 4));
    unsat(
        "immediate storage arguments and exact guard order",
        Bool::or(&[
            mismatch(&trace[0], &valid, &[x.clone(), amount, word(1)]),
            mismatch(&trace[1], &later, &[x.clone(), next.clone(), word(0)]),
            inequivalence(
                out,
                Outcome {
                    word: next,
                    trap: Bool::or(&[later.not(), second.clone()]),
                },
            ),
        ]),
    );
    // The same host accepts either write. Check that both branches
    // are feasible even after disabling host failures.
    for (key, reaches) in [(7, false), (8, true)] {
        let witness = Bool::and(&[
            x.eq(word(tagged(key, 4))),
            first.not(),
            second.not(),
            trace[0].enabled.clone(),
            trace[1].enabled.eq(Bool::from_bool(reaches)),
        ]);
        assert_eq!(solver_for(witness).check(), SatResult::Sat);
    }
}

fn replay(bytes: &[u8], x: u64) -> Result<u64, wasmi::Error> {
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
    run.call(&mut store, x as i64).map(|n| n as u64)
}

#[test]
fn changing_one_actual_folded_literal_has_a_replayable_distinguishing_input() {
    let bytes = compile(
        "n:u32",
        "u32",
        r#"
        let a=23u32;
        let b=47u32;
        let product=a*b;
        if n==0 { product+5u32 } else { n }
    "#,
    );
    let expected = tagged(23 * 47 + 5, 4);
    let replacement = tagged(23 * 47 + 6, 4);
    let x = BV::new_const("literal_witness", 64);
    let args = std::slice::from_ref(&x);
    let mismatch = |wasm: &[u8]| {
        inequivalence(
            Module::parse(wasm).run("run", args),
            Outcome {
                word: x.extract(63, 32).eq(u32v(0)).ite(&word(expected), &x),
                trap: u32_tag(&x).not(),
            },
        )
    };
    unsat(
        "folded product and sum retain a live conditional",
        mismatch(&bytes),
    );
    let hits = sites(&bytes, expected);
    let [at] = hits.as_slice() else {
        panic!("expected one literal, got {hits:?}")
    };
    let encode = |n: u64| {
        let mut op = vec![];
        Instruction::I64Const(n as i64).encode(&mut op);
        op
    };
    let old = encode(expected);
    let new = encode(replacement);
    assert_eq!(old.len(), new.len());
    let mut changed = bytes.clone();
    let site = &mut changed[*at..*at + old.len()];
    assert_eq!(site, old.as_slice());
    site.copy_from_slice(&new);
    let solver = solver_for(mismatch(&changed));
    assert_eq!(solver.check(), SatResult::Sat);
    let witness = solver
        .get_model()
        .unwrap()
        .eval(&x, true)
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(witness, tagged(0, 4));
    assert_eq!(replay(&bytes, witness).unwrap(), expected);
    assert_eq!(replay(&changed, witness).unwrap(), replacement);
    for version in [&bytes, &changed] {
        assert_eq!(replay(version, tagged(1, 4)).unwrap(), tagged(1, 4));
        assert!(replay(version, witness | 0x100).is_err());
        assert!(replay(version, tagged(0, 5)).is_err());
    }
}

#[test]
fn redundant_word_casts_keep_the_full_input_check_and_the_real_narrowing() {
    let input = BV::new_const("unchecked_carrier", 64);
    for (ty, ptr, tag) in [("u32", "usize", 4), ("i32", "isize", 5)] {
        let args = format!("x:{ty}");
        let base = compile(&args, ty, "x");
        let body = format!("assert!(7u32 + 9u32 == 16u32); x as {ptr} as {ty}");
        let bytes = compile(&args, ty, &body);
        assert_eq!(bytes, base, "{body}");
        let invalid = input.extract(31, 0).ne(u32v(tag));
        prove(
            &body,
            &bytes,
            std::slice::from_ref(&input),
            Outcome {
                word: input.clone(),
                trap: invalid.clone(),
            },
        );
        for width in [8, 16] {
            let narrow = format!("{}{}", &ty[..1], width);
            let body = format!("let n=x as {narrow}; n as {ty}");
            let bits = input.extract(31 + width, 32);
            let payload = if tag == 5 {
                bits.sign_ext(32 - width)
            } else {
                bits.zero_ext(32 - width)
            };
            prove(
                &body,
                &compile(&args, ty, &body),
                std::slice::from_ref(&input),
                Outcome {
                    word: payload.concat(u32v(tag)),
                    trap: invalid.clone(),
                },
            );
        }
    }
}

#[test]
fn failing_asserts_and_effectful_guards_still_reject_their_inputs() {
    let x = BV::new_const("assertion_carrier", 64);
    for (body, trap) in [
        (
            "if x==8 { assert!(2u32*3u32==7u32); } x",
            x.extract(63, 32).eq(u32v(8)),
        ),
        (
            "let one=1u32; assert!(x+one!=0u32); x",
            x.extract(63, 32).eq(u32v(u32::MAX)),
        ),
        ("assert!(x==9u32); x", x.extract(63, 32).ne(u32v(9))),
    ] {
        prove(
            body,
            &compile("x:u32", "u32", body),
            std::slice::from_ref(&x),
            Outcome {
                word: x.clone(),
                trap: Bool::or(&[trap, u32_tag(&x).not()]),
            },
        );
    }
}

#[test]
fn scalar_short_circuits_preserve_the_live_divide_by_zero() {
    let x = BV::new_const("branch_carrier", 64);
    let n = x.extract(63, 32);
    let trap = Bool::or(&[u32_tag(&x).not(), n.eq(u32v(0))]);
    let expect = n.bvule(u32v(12)).ite(&word(1), &word(0));
    for body in [
        "true && 100u32/x>7u32",
        "false || 100u32/x>7u32",
        "let yes=1u32<2u32; if yes { 100u32/x>7u32 } else { false }",
    ] {
        let bytes = compile("x:u32", "bool", body);
        // A source binding can leave a local declaration. Compare every
        // function's instruction stream including validation and calls.
        fn code(wasm: &[u8]) -> Vec<&[u8]> {
            Parser::new(0)
                .parse_all(wasm)
                .filter_map(|p| match p.unwrap() {
                    Payload::CodeSectionEntry(f) => {
                        let start = f.get_operators_reader().unwrap().original_position();
                        Some(&wasm[start..f.range().end])
                    }
                    _ => None,
                })
                .collect()
        }
        assert_eq!(
            code(&bytes),
            code(&compile("x:u32", "bool", "100u32/x>7u32")),
            "{body}"
        );
        prove(
            body,
            &bytes,
            std::slice::from_ref(&x),
            Outcome {
                word: expect.clone(),
                trap: trap.clone(),
            },
        );
    }
}

// The saved value crosses a conditional overwrite and a loop back edge.
// A read from the original slot after either write is observably wrong.
#[test]
fn a_mutable_source_cannot_replace_its_snapshot_on_a_back_edge() {
    let xs = ["data", "other", "count"].map(|n| BV::new_const(format!("copy_{n}"), 64));
    let [a, b, n] = xs.each_ref().map(|v| v.extract(63, 32));
    let input = Bool::and(&xs.each_ref().map(u32_tag));
    let bytes = compile(
        "a:u32,b:u32,n:u32",
        "u32",
        r#"
        let mut value=a;
        let initial=value;
        let mut total=0u32;
        #[bounded(4)] for i in 0..n {
            let saved=value;
            let next=if i==1 { let branch=b; branch } else { value.wrapping_add(1) };
            value=next;
            total=total.wrapping_add(saved);
        }
        initial ^ total
    "#,
    );
    // Before each of the four steps the sequence is a,a+1,b,b+1.
    let mut expected = u32v(0);
    for (i, v) in [a.clone(), a.bvadd(u32v(1)), b.clone(), b.bvadd(u32v(1))]
        .into_iter()
        .enumerate()
    {
        expected = n.bvugt(u32v(i as u32)).ite(&expected.bvadd(&v), &expected);
    }
    prove(
        "copy snapshots and rechecked bound",
        &bytes,
        &xs,
        Outcome {
            word: pack(&a.bvxor(&expected)),
            trap: Bool::or(&[input.not(), n.bvugt(u32v(4))]),
        },
    );
}

#[test]
fn only_live_operations_survive_dropped_constants_and_known_empty_options() {
    let x = BV::new_const("divisor", 64);
    let payload = x.extract(63, 32);
    let trap = Bool::or(&[x.extract(31, 0).ne(u32v(4)), payload.eq(u32v(0))]);
    let code = r#"
        let zero = 0u32;
        let yes = true;
        let _ = 119u32;
        let _ = 119u32;
        let _ = 119u32;
        let _ = 119u32;
        let _ = 7u32 / x;
        let chosen = if yes { Some(x) } else { None };
        if x<42 {zero} else {chosen.unwrap()}
    "#;
    let bytes = compile("x:u32", "u32", code);
    assert!(sites(&bytes, tagged(119, 4)).is_empty());
    assert!(!Parser::new(0)
        .parse_all(&bytes)
        .any(|p| matches!(p.unwrap(), Payload::ImportSection(_))));
    prove(
        "unread shared constants vanish but the live division and optional payload remain",
        &bytes,
        std::slice::from_ref(&x),
        Outcome {
            word: payload.bvult(u32v(42)).ite(&word(4), &x),
            trap,
        },
    );
}

#[test]
fn an_immediate_option_test_preserves_both_saved_words_and_the_taken_trap() {
    let bytes = compile(
        "n:u32",
        "u32",
        r#"
        let chosen=if n!=0 { Some(n+1u32) } else { None };
        let mark=if let Some(v)=chosen { v.wrapping_add(1u32) } else {19u32};
        mark ^ chosen.unwrap_or(71u32)
    "#,
    );
    let raw = BV::new_const("join_input", 64);
    let n = raw.extract(63, 32);
    let some = n.bvadd(u32v(1));
    let want = n
        .eq(u32v(0))
        .ite(&u32v(19 ^ 71), &some.bvxor(some.bvadd(u32v(1))));
    let bad = Bool::or(&[u32_tag(&raw).not(), n.eq(u32v(u32::MAX))]);
    let disagreement = |blob: &[u8]| {
        inequivalence(
            Module::parse(blob).run("run", std::slice::from_ref(&raw)),
            Outcome {
                word: pack(&want),
                trap: bad.clone(),
            },
        )
    };
    require_unsat(
        "option producer and continuation with a live later read",
        solver_for(disagreement(&bytes)),
    );
    // A bad default must distinguish exactly the empty case. The saved
    // word after that branch still supplies the separate unwrap_or.
    let found = sites(&bytes, tagged(19, 4));
    let [site] = found.as_slice() else {
        panic!("one empty arm")
    };
    let mut edited = bytes.clone();
    let mut replacement = Vec::new();
    Instruction::I64Const(tagged(18, 4) as i64).encode(&mut replacement);
    edited[*site..*site + replacement.len()].copy_from_slice(&replacement);
    let differs = disagreement(&edited);
    require_unsat(
        "only the empty branch observes the altered default",
        solver_for(differs.xor(raw.eq(word(4)))),
    );
    assert_eq!(solver_for(differs).check(), SatResult::Sat);
    assert_eq!(replay(&bytes, 4).unwrap(), tagged(19 ^ 71, 4));
    assert_eq!(replay(&edited, 4).unwrap(), tagged(18 ^ 71, 4));
    assert!(replay(&bytes, tagged(u32::MAX, 4)).is_err());
}
