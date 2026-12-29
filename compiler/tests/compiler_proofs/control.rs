//! Direct source specifications for control-flow and failure boundaries.
use super::*;
use z3::ast::Int;

#[path = "immediate.rs"]
mod immediate;
#[path = "control/radix.rs"]
mod radix;

fn u32_tag(v: &BV) -> Bool {
    v.extract(31, 0).eq(u32v(4))
}
fn pack(n: &BV) -> BV {
    n.concat(u32v(4))
}

#[test]
fn a_literal_parse_projects_the_integer_without_allocating_a_host_pair() {
    // Module::parse rejects any host import. These include the same
    // ABI promotions as the integer guest generator.
    for (src, dst, tag) in [
        ("u8", "u32", 4),
        ("i8", "i32", 5),
        ("u16", "u32", 4),
        ("i16", "i32", 5),
        ("u32", "u32", 4),
        ("i32", "i32", 5),
        ("usize", "u32", 4),
        ("isize", "i32", 5),
        ("u64", "u64", 6),
        ("i64", "i64", 7),
        ("u128", "u128", 10),
        ("i128", "i128", 11),
    ] {
        let mut body = format!(r#"{src}::from_str_radix("3f",16).ok()"#);
        if src != dst {
            body = format!("({body}).map(|x| x as {dst})");
        }
        let expected = (63u64 << if tag < 6 { 32 } else { 8 }) | tag;
        prove(
            &body,
            &compile("", &format!("Option<{dst}>"), &body),
            &[],
            total(word(expected)),
        );
    }
}

#[test]
fn both_projections_evaluate_the_only_payload_even_on_the_absent_arm() {
    let x = BV::new_const("checked_payload", 64);
    let n = x.extract(63, 32);
    let trap = Bool::or(&[u32_tag(&x).not(), n.eq(u32v(u32::MAX))]);
    for (constructor, method, keep) in [
        ("Ok", "ok", true),
        ("Err", "ok", false),
        ("Ok", "err", false),
        ("Err", "err", true),
    ] {
        let source = format!("Result::<u32,u32>::{constructor}(n+1).{method}()");
        prove(
            &source,
            &compile("n:u32", "Option<u32>", &source),
            std::slice::from_ref(&x),
            Outcome {
                word: if keep {
                    pack(&n.bvadd(u32v(1)))
                } else {
                    word(2)
                },
                trap: trap.clone(),
            },
        );
    }
}

#[test]
fn removing_a_discarded_division_has_a_replayable_counterexample() {
    let original = compile(
        "n:u32",
        "Option<u32>",
        "Result::<u32,u32>::Err(7u32/n).ok()",
    );
    let changed = compile("n:u32", "Option<u32>", "Result::<u32,u32>::Err(n).ok()");
    let x = BV::new_const("discarded_divisor", 64);
    let args = std::slice::from_ref(&x);
    let expected = || Outcome {
        word: word(2),
        trap: Bool::or(&[u32_tag(&x).not(), x.extract(63, 32).eq(u32v(0))]),
    };
    prove("discarded division", &original, args, expected());
    let solver = solver_for(inequivalence(
        Module::parse(&changed).run("run", args),
        expected(),
    ));
    assert_eq!(solver.check(), SatResult::Sat);
    let witness = solver
        .get_model()
        .unwrap()
        .eval(&x, true)
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(witness, 4); // canonical u32 zero
    let replay = |bytes: &[u8]| {
        let engine = wasmi::Engine::default();
        let module = wasmi::Module::new(&engine, bytes).unwrap();
        let mut store = wasmi::Store::new(&engine, ());
        let instance = wasmi::Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
        run.call(&mut store, witness as i64)
    };
    assert!(replay(&original).is_err());
    assert_eq!(replay(&changed).unwrap(), 2);
}

#[test]
fn fixed_width_bitvector_results_satisfy_their_numeric_ranges() {
    // A range assumption is unnecessary after interpreting a bitvector of
    // the destination width. Check this independently of the guest model.
    for width in [32u32, 64, 128, 256] {
        let x = BV::new_const("x", width);
        for signed in [false, true] {
            let n = x.to_int(signed);
            let limit = (0..width - u32::from(signed)).fold(Int::from(1), |v, _| v * 2);
            let lo = if signed {
                limit.unary_minus()
            } else {
                Int::from(0)
            };
            unsat(
                &format!("bitvector range {width} signed={signed}"),
                Bool::or(&[n.lt(lo), n.ge(limit)]),
            );
        }
    }
}

#[test]
fn an_option_exit_skips_the_rest_of_the_callback_only() {
    let x = BV::new_const("x", 64);
    let n = x.extract(63, 32);
    let invalid = Bool::and(&[x.ne(word(2)), u32_tag(&x).not()]);
    let none = Bool::or(&[x.eq(word(2)), n.eq(u32v(9)), n.bvugt(u32v(u32::MAX - 2))]);
    let answer = pack(&n.bvadd(u32v(2)));
    let source = "a.and_then(|x| {if x==9 { return None; } x.checked_add(2)})";
    prove(
        "Option callback with return",
        &compile("a:Option<u32>", "Option<u32>", source),
        std::slice::from_ref(&x),
        Outcome {
            word: none.ite(&word(2), &answer),
            trap: invalid.clone(),
        },
    );
    let source = r#"
      let mut visits=0u32;
      let out=a.and_then(|v| -> Option<u32> {
          visits+=1;
          let next=v.checked_add(2)?;
          visits+=1;
          Some(next)
      });
      out.unwrap_or(0).wrapping_add(visits)
    "#;
    let ordinary = pack(&n.bvadd(u32v(4)));
    let out = x.eq(word(2)).ite(
        &pack(&u32v(0)),
        &n.bvugt(u32v(u32::MAX - 2)).ite(&pack(&u32v(1)), &ordinary),
    );
    prove(
        "Option residual and captured locals",
        &compile("a:Option<u32>", "u32", source),
        &[x],
        Outcome {
            word: out,
            trap: invalid,
        },
    );
}

#[test]
fn short_circuit_and_eager_option_arguments_have_different_traps() {
    let n = BV::new_const("n", 64);
    let b = BV::new_const("enabled", 64);
    let sum = pack(&n.extract(63, 32).bvadd(u32v(1)));
    let overflow = n.extract(63, 32).eq(u32v(u32::MAX));
    let output = b.eq(word(1)).ite(&sum, &word(2));
    for (expr, eager) in [("b.then_some(n+1)", true), ("b.then(|| n+1)", false)] {
        let evaluated = if eager {
            Bool::from_bool(true)
        } else {
            b.eq(word(1))
        };
        let trap = Bool::or(&[
            b.bvugt(word(1)),
            u32_tag(&n).not(),
            Bool::and(&[evaluated, overflow.clone()]),
        ]);
        prove(
            expr,
            &compile("b:bool,n:u32", "Option<u32>", expr),
            &[b.clone(), n.clone()],
            Outcome {
                word: output.clone(),
                trap,
            },
        );
    }
}

#[test]
fn result_tag_and_error_translation() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contracterror] enum Reject { Missing=3, TooLarge=6 }
        #[contract] pub fn run(n:u32)->Result<u32,Reject> reads {} {
            n.checked_add(2).ok_or(Reject::Missing).map_err(|_|Reject::TooLarge)
        }"#,
    );
    let x = BV::new_const("x", 64);
    let n = x.extract(63, 32);
    let failed = n.bvugt(u32v(u32::MAX - 2));
    let code = word((6u64 << 32) | 3);
    let result = failed.ite(&code, &pack(&n.bvadd(u32v(2))));
    prove(
        "contract error wire code",
        &bytes,
        std::slice::from_ref(&x),
        Outcome {
            word: result,
            trap: u32_tag(&x).not(),
        },
    );
}

#[test]
fn bounded_search_and_labelled_early_exits() {
    let x = BV::new_const("x", 64);
    let n = x.extract(63, 32);
    let trap = u32_tag(&x).not();
    let cap = pack(&n.bvult(u32v(3)).ite(&n, &u32v(3)));
    for (label, body) in [
        (
            "loop value",
            "let mut i=0u32; #[bounded(4)] loop { if i==n || i==3 {break i;} i+=1; }",
        ),
        (
            "bounded for",
            "let mut i=0u32; for j in 0..3 { if n==j { break; } i+=1; } i",
        ),
        ("iterator take", "(0..3).take(n as usize).count() as u32"),
    ] {
        prove(
            label,
            &compile("n:u32", "u32", body),
            std::slice::from_ref(&x),
            Outcome {
                word: cap.clone(),
                trap: trap.clone(),
            },
        );
    }
    let bytes = compile(
        "n:u32",
        "u32",
        r#"
        let mut visits=0u32;
        'outer: for i in 0..3 {
            for j in 0..2 {
                if n==i { break 'outer; }
                if j==1 { continue 'outer; }
                visits+=1;
            }
        }
        visits
    "#,
    );
    prove(
        "labelled loop branches",
        &bytes,
        &[x],
        Outcome { word: cap, trap },
    );
}

#[test]
fn overlapping_ranges_retry_a_guard_only_on_their_intersection() {
    let x = BV::new_const("x", 64);
    let n = x.extract(63, 32);
    let first = n.bvule(u32v(5));
    let second = Bool::and(&[n.bvuge(u32v(3)), n.bvule(u32v(7))]);
    let visits = flag(first.clone(), 32).bvadd(flag(second.clone(), 32));
    let cost = Bool::and(&[first, second]).ite(&n, &u32v(0));
    let body = r#"let mut count=0u32;
        let price=match n {
            x @ 0..=5 | x @ 3..=7 if {count+=1;count>1} => x,
            _=>0u32
        };
        count*10+price"#;
    prove(
        "overlapping range guard retries",
        &compile("n:u32", "u32", body),
        std::slice::from_ref(&x),
        Outcome {
            word: pack(&visits.bvmul(u32v(10)).bvadd(&cost)),
            trap: u32_tag(&x).not(),
        },
    );
}

#[test]
fn a_let_chain_preserves_the_outer_scope_and_fails_closed_on_bad_tags() {
    let x = BV::new_const("x", 64);
    let step = BV::new_const("step", 64);
    let n = x.extract(63, 32);
    let valid = Bool::and(&[Bool::or(&[x.eq(word(2)), u32_tag(&x)]), u32_tag(&step)]);
    let sum = n.zero_ext(1).bvadd(step.extract(63, 32).zero_ext(1));
    let ok = Bool::and(&[
        x.ne(word(2)),
        n.ne(u32v(0)),
        sum.extract(32, 32).eq(BV::from_u64(0, 1)),
    ]);
    let expected = ok.ite(&sum.extract(31, 0), &u32v(7));
    let code = r#"let x=7u32;
        if let Some(x)=notice && x!=0 && let Some(n)=x.checked_add(step) {n}else{x}"#;
    prove(
        "let chain checked addition",
        &compile("notice:Option<u32>,step:u32", "u32", code),
        &[x, step],
        Outcome {
            word: pack(&expected),
            trap: valid.not(),
        },
    );
}

#[test]
fn while_let_rechecks_the_guard_after_the_last_permitted_iteration() {
    let x = BV::new_const("x", 64);
    let n = x.extract(63, 32);
    let code = r#"let mut left=Some(n);
      let mut count=0u32;
      #[bounded(3)] while let Some(i)=left && i>0 {
        left=i.checked_sub(1);
        count+=1;
      }
      count"#;
    let trap = Bool::or(&[u32_tag(&x).not(), n.bvugt(u32v(3))]);
    prove(
        "while let bound and final guard",
        &compile("n:u32", "u32", code),
        std::slice::from_ref(&x),
        Outcome {
            word: x.clone(),
            trap,
        },
    );
}

#[test]
fn lazy_consumers_preserve_order_exhaustion_and_tuple_copies() {
    let x = BV::new_const("x", 64);
    let n = x.extract(63, 32);
    let dispatch = |cases: [u32; 6]| {
        cases[1..]
            .iter()
            .enumerate()
            .fold(u32v(cases[0]), |rest, (i, answer)| {
                n.eq(u32v(i as u32)).ite(&u32v(*answer), &rest)
            })
    };
    for (label, body, cases) in [
        (
            "zip filtered right",
            r#"
            (0u32..4).zip((1u32..5).filter(|x| *x!=n))
                .fold(0u32, |s,(x,y)| s*10 + x+y)"#,
            [1357, 1357, 246, 146, 136, 135],
        ),
        (
            "zip inclusive max and left visits",
            r#"
            let mut visits=0u32;
            let mut last=0u32;
            for (x,y) in (1u32..=5).inspect(|_|visits+=1).zip((u32::MAX-1)..=u32::MAX) {
                last=x + (u32::MAX-y);
                if n==x {break;}
            }
            visits*10+last"#,
            [32, 32, 12, 22, 32, 32],
        ),
        (
            "chain reverse and skip",
            r#"
            (1u32..3).chain(3u32..=4).rev().filter(|x| *x!=n)
                .fold(0u32,|s,x| s*10+x)"#,
            [4321, 4321, 432, 431, 421, 321],
        ),
        (
            "chain direct and take",
            r#"
            (1u32..3).chain(3u32..5).take(n.min(4) as usize)
                .fold(0u32,|s,x| s*10+x)"#,
            [1234, 0, 1, 12, 123, 1234],
        ),
        (
            "stable smallest key",
            "(1u32..5).min_by_key(|v| *v!=n).unwrap()",
            [1, 1, 1, 2, 3, 4],
        ),
        (
            "last largest key",
            "(1u32..5).max_by_key(|v| *v==n).unwrap()",
            [4, 4, 1, 2, 3, 4],
        ),
        (
            "reverse position",
            "(1u32..5).rposition(|v|v==n).unwrap_or(9) as u32",
            [9, 9, 0, 1, 2, 3],
        ),
        (
            "prefix scan stops before failed emission",
            "(1u32..5).scan(0u32,|s,i|{*s+=i; (n!=i).then_some(*s)}).sum::<u32>()",
            [20, 20, 0, 1, 4, 10],
        ),
        (
            "cyclic cursor",
            "#[bounded(4)] (1u32..3).cycle().take(n.min(4) as usize).fold(0u32,|s,i|s*10+i)",
            [1212, 0, 1, 12, 121, 1212],
        ),
        (
            "repeated peek one evaluation and shared cursor",
            r#"let mut calls=0u32;
            let mut it=(1u32..5).inspect(|_|calls+=1).peekable();
            let a=it.peek().copied().unwrap();
            let b=it.peek().copied().unwrap();
            let k=it.by_ref().take(n.min(4) as usize).count() as u32;
            let next=it.next().unwrap_or(0);
            calls*1000+a*100+b*10+next+k"#,
            [4114, 1111, 2113, 3115, 4117, 4114],
        ),
        (
            "comparison at the first different item",
            "if (1u32..4).cmp((1u32..5).filter(|v|*v!=n)).is_lt() {1}else{0}",
            [1, 1, 1, 1, 1, 0],
        ),
        (
            "flattened optional sequence",
            "(1u32..5).map(|v|(v!=n).then_some(v)).flatten().sum::<u32>()",
            [10, 10, 9, 8, 7, 6],
        ),
        (
            "reverse take excludes the original suffix",
            "(1u32..5).take(n as usize).rev().fold(0u32,|s,x|s*10+x)",
            [4321, 0, 1, 21, 321, 4321],
        ),
        (
            "reverse skip excludes the original prefix",
            "(1u32..5).skip(n as usize).rev().fold(0u32,|s,x|s*10+x)",
            [0, 4321, 432, 43, 4, 0],
        ),
        (
            "reverse zip matches equal original positions",
            "(1u32..5).zip(6u32..9).rev().take(n as usize).fold(0u32,|s,(x,y)|s*100+x*10+y)",
            [382716, 0, 38, 3827, 382716, 382716],
        ),
        (
            "reverse stride aligns with the last retained position",
            "(1u32..5).step_by(2).rev().take(n as usize).fold(0u32,|s,x|s*10+x)",
            [31, 0, 3, 31, 31, 31],
        ),
    ] {
        let value = dispatch(cases);
        prove(
            label,
            &compile("n:u32", "u32", body),
            std::slice::from_ref(&x),
            Outcome {
                word: pack(&value),
                trap: u32_tag(&x).not(),
            },
        );
    }
}

#[test]
fn forwarding_a_growing_range_preserves_the_endpoints_and_the_final_guard() {
    // These kernels have no imports. The endpoint changes between the
    // collection and its consumer must not change the visited values.
    let x = BV::new_const("count", 64);
    let n = x.extract(63, 32);
    let answer = n
        .eq(u32v(3))
        .ite(&u32v(3), &n.eq(u32v(2)).ite(&u32v(1), &u32v(0)));
    let trap = Bool::or(&[u32_tag(&x).not(), n.bvugt(u32v(3))]);
    for (name, insert) in [
        ("forward for_each", "(0u32..limit).for_each(|k|v.push(k));"),
        ("forward extend", "v.extend(0u32..limit);"),
    ] {
        let source = format!(
            r#"
            let mut limit=n;
            let mut v=alloc::vec![];
            {insert}
            limit=0;
            let mut total=limit;
            #[bounded(3)]
            for k in v {{ total+=k; }}
            total"#
        );
        prove(
            name,
            &compile("n:u32", "u32", &source),
            std::slice::from_ref(&x),
            Outcome {
                word: pack(&answer),
                trap: trap.clone(),
            },
        );
    }
}

#[test]
fn guest_range_length_is_exact_for_every_pair_of_signed_words() {
    let a = BV::new_const("start", 64);
    let b = BV::new_const("end", 64);
    let start = a.extract(63, 32).sign_ext(1);
    let end = b.extract(63, 32).sign_ext(1);
    let length = end
        .bvsgt(&start)
        .ite(&end.bvsub(&start).extract(31, 0), &u32v(0));
    let trap = Bool::or(&[a.extract(31, 0).ne(u32v(5)), b.extract(31, 0).ne(u32v(5))]);
    prove(
        "signed guest range length",
        &compile("a:i32,b:i32", "u32", "(a..b).len() as u32"),
        &[a, b],
        Outcome {
            word: pack(&length),
            trap,
        },
    );
}

fn loops(bytes: &[u8]) -> usize {
    wasmparser::Parser::new(0)
        .parse_all(bytes)
        .filter_map(|p| match p.unwrap() {
            wasmparser::Payload::CodeSectionEntry(body) => Some(
                body.get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .filter(|op| matches!(op, Ok(wasmparser::Operator::Loop { .. })))
                    .count(),
            ),
            _ => None,
        })
        .sum()
}

#[test]
fn a_compact_back_edge_rechecks_its_limit_and_breaks_before_the_next_guard() {
    let x = BV::new_const("iterations", 64);
    let n = x.extract(63, 32);
    // The counter is private to this Wasm loop. A regular input cannot
    // change the permitted iteration count. On exactly 24 it exits normally.
    let program = compile(
        "n:u32",
        "u32",
        r#"
        let mut i=0u32;
        let mut score=7u32;
        #[bounded(24)] while i<n {
            i+=1;
            score=score.wrapping_add(5);
            score=score.wrapping_sub(2);
        }
        score
    "#,
    );
    assert_eq!(loops(&program), 1);
    let expected = n.bvmul(u32v(3)).bvadd(u32v(7));
    prove(
        "counted Wasm loop, zero, exact bound and exhaustion",
        &program,
        std::slice::from_ref(&x),
        Outcome {
            word: pack(&expected),
            trap: Bool::or(&[u32_tag(&x).not(), n.bvugt(u32v(24))]),
        },
    );

    let program = compile(
        "n:u32",
        "u32",
        r#"
        let mut i=0u32;
        let mut score=0u32;
        #[bounded(20)] while i<n {
            i+=1;
            if i==8 {break;}
            if i==3 {continue;}
            score+=1;
        }
        score
    "#,
    );
    assert_eq!(loops(&program), 1);
    let cap = n.bvult(u32v(7)).ite(&n, &u32v(7));
    let expected = cap.bvsub(flag(n.bvuge(u32v(3)), 32));
    prove(
        "compact break and continue preserve both local exits",
        &program,
        std::slice::from_ref(&x),
        Outcome {
            word: pack(&expected),
            trap: u32_tag(&x).not(),
        },
    );
}

#[test]
fn eager_boolean_assignments_evaluate_both_sides_exactly_once() {
    let left = BV::new_const("left", 64);
    let right = BV::new_const("right", 64);
    let bad_tag = Bool::or(&[left.bvugt(word(1)), right.bvugt(word(1))]);
    let a = left.eq(word(1));
    let b = right.eq(word(1));
    for (op, bit) in [
        ("&", Bool::and(&[a.clone(), b.clone()])),
        ("|", Bool::or(&[a.clone(), b.clone()])),
        ("^", a.xor(&b)),
    ] {
        for assignment in [false, true] {
            let setup = if assignment {
                format!("let mut ok=a;ok {op}= {{visits+=1;b}};")
            } else {
                format!("let ok=a {op} {{visits+=1;b}};")
            };
            let body = format!("let mut visits=0u32;{setup} if ok{{visits+2}}else{{visits}}");
            prove(
                &format!("eager {op} assignment={assignment}"),
                &compile("a:bool,b:bool", "u32", &body),
                &[left.clone(), right.clone()],
                Outcome {
                    word: pack(&bit.ite(&u32v(3), &u32v(1))),
                    trap: bad_tag.clone(),
                },
            );
        }
    }
}

#[test]
fn inclusive_front_and_back_share_the_singleton_even_at_the_last_word() {
    let x = BV::new_const("first_seat", 64);
    let y = BV::new_const("last_seat", 64);
    let a = x.extract(63, 32);
    let b = y.extract(63, 32);
    let trap = Bool::or(&[u32_tag(&x).not(), u32_tag(&y).not()]);
    for (first, last, expected) in [("next", "next_back", &b), ("next_back", "next", &a)] {
        let source = format!("let mut seats=a..=b; let _front=seats.{first}(); seats.{last}()");
        // Removing either endpoint leaves the opposite endpoint iff a < b.
        prove(
            &format!("inclusive range {first} then {last}"),
            &compile("a:u32,b:u32", "Option<u32>", &source),
            &[x.clone(), y.clone()],
            Outcome {
                word: a.bvult(&b).ite(&pack(expected), &word(2)),
                trap: trap.clone(),
            },
        );
    }
}

#[test]
fn a_rejected_peek_keeps_the_adjusted_item_without_a_second_pull() {
    let x = BV::new_const("pending_bid", 64);
    let y = BV::new_const("cutoff", 64);
    let a = x.extract(63, 32);
    let b = y.extract(63, 32);
    let trap = Bool::or(&[u32_tag(&x).not(), u32_tag(&y).not()]);
    let adjusted = a.bvadd(u32v(1));
    let source = r#"
        let mut bids = (a..=a).peekable();
        let receipt:Option<u32>=bids.next_if_map_mut(|n|{
            *n=n.wrapping_add(1);
            if *n<=b {Some(*n)} else {None}
        });
        bids.next()
    "#;
    prove(
        "conditional pop retains rejected mutation",
        &compile("a:u32,b:u32", "Option<u32>", source),
        &[x, y],
        Outcome {
            word: adjusted.bvule(&b).ite(&word(2), &pack(&adjusted)),
            trap,
        },
    );
}
