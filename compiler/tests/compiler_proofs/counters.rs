//! Inductive check for the counter surrounding a bounded loop. Keep the
//! meaning of the guard and body opaque. The hypothesis is that each region
//! already implements its own source fragment. Only the template can read
//! or write the scratch local. We check that separation in the actual code.
use super::*;
use wasmparser::{BlockType, Operator as Op, Parser, Payload};

fn check_shape(bytes: &[u8], bound: i64, stride: i64, addresses: &[i64]) -> Vec<usize> {
    let mut address_sites = Vec::new();
    let mut found = 0;
    for part in Parser::new(0).parse_all(bytes) {
        let Payload::CodeSectionEntry(body) = part.unwrap() else {
            continue;
        };
        let (ops, pcs): (Vec<_>, Vec<_>) = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .map(Result::unwrap)
            .unzip();
        let Some(head) = ops.iter().position(|o| matches!(o, Op::Loop { .. })) else {
            continue;
        };
        found += ops
            .iter()
            .filter(|op| matches!(op, Op::Loop { .. }))
            .count();
        let Op::LocalSet { local_index: slot } = ops[head - 1] else {
            panic!("expected counter")
        };
        let get = || Op::LocalGet { local_index: slot };
        let set = || Op::LocalSet { local_index: slot };
        assert_eq!(
            &ops[head - 2..=head],
            &[
                Op::I64Const {
                    value: -bound * stride
                },
                set(),
                Op::Loop {
                    blockty: BlockType::Empty
                },
            ]
        );
        // Both kernels end their guard in a checked unsigned comparison.
        let test = [
            Op::I64LtU,
            Op::If {
                blockty: BlockType::Empty,
            },
            get(),
            Op::I64Eqz,
            Op::If {
                blockty: BlockType::Empty,
            },
            Op::Unreachable,
            Op::End,
        ];
        let tail = [
            get(),
            Op::I64Const { value: stride },
            Op::I64Add,
            set(),
            Op::Br { relative_depth: 1 },
            Op::End,
            Op::End,
        ];
        let guard_end = ops
            .windows(test.len())
            .position(|slice| slice == test)
            .unwrap();
        let body_end = ops
            .windows(tail.len())
            .position(|slice| slice == tail)
            .unwrap();
        assert!(head + 1 < guard_end && guard_end + test.len() < body_end);
        // The source continues after the loop. Its unit is discarded.
        assert!(!matches!(
            ops.get(body_end + tail.len()),
            Some(Op::I64Const { value: 2 })
        ));
        // The sole additional permitted use is a displacement in
        // a prescribed private address. No tee or other read is legal.
        let uses: Vec<_> = ops
            .iter()
            .enumerate()
            .filter_map(|(i, op)| match op {
                Op::LocalGet { local_index }
                | Op::LocalSet { local_index }
                | Op::LocalTee { local_index }
                    if *local_index == slot =>
                {
                    Some(i)
                }
                _ => None,
            })
            .collect();
        let mut expected = vec![head - 1, guard_end + 2, body_end, body_end + 3];
        let indexed = uses
            .iter()
            .copied()
            .filter(|i| !expected.contains(i))
            .collect::<Vec<_>>();
        assert_eq!(indexed.len(), addresses.len());
        for (&i, &base) in indexed.iter().zip(addresses) {
            assert!(i > head + 1 && i + 1 < body_end);
            assert_eq!(
                &ops[i - 1..=i + 1],
                &[
                    Op::I64Const {
                        value: base + bound * stride
                    },
                    get(),
                    Op::I64Add
                ]
            );
            address_sites.push(pcs[i]);
        }
        expected.extend(indexed);
        expected.sort();
        assert_eq!(uses, expected);
    }
    assert_eq!(found, 1, "missing or extra loop for bound {bound}");
    address_sites
}

#[test]
fn every_compact_bound_has_the_same_private_counter_template() {
    // A large, allocation-free loop chooses the counted form even for 2.
    let updates = "x=x.wrapping_add(i);".repeat(26);
    for n in 2..=64 {
        let body =
            format!("let mut x=n;let mut i=0u32; #[bounded({n})] while i<n {{i+=1;{updates}}}x");
        check_shape(&compile("n:u32", "u32", &body), n, 1, &[]);
    }
}

// Invariant at the guard: counter = -remaining (mod 2^64). The
// reference machine checks the guard first, and traps on the *next*
// true guard after all iterations are consumed. On normal exit the
// branch skips the scratch increment and every other body instruction.
fn counterexample(stride: &BV, delta: &BV) -> Bool {
    let remaining = BV::new_const("remaining", 64);
    let counter = BV::new_const("private_counter", 64);
    let guard = Bool::new_const("run_body");
    let resumes = Bool::new_const("reaches_back_edge");
    let relation = Bool::and(&[
        remaining.bvule(word(64)),
        stride.bvugt(word(0)),
        stride.bvule(word(65536)),
        counter.eq(remaining.bvmul(stride).bvneg()),
    ]);
    let allowed = remaining.bvugt(word(0));
    let exhaustion = Bool::and(&[guard.clone(), allowed.not()]);
    let enter = Bool::and(&[guard.clone(), allowed]);
    let repeat = Bool::and(&[enter.clone(), resumes.clone()]);
    let after = remaining.bvsub(word(1));

    // The comparison provides an i32 condition. A general guard
    // converts a word with i64.eqz and i32.eqz first. Only a continuing
    // body follows br 1 to the header.
    let exit = guard.not();
    let trap = Bool::and(&[exit.not(), counter.eq(word(0))]);
    let execute = Bool::and(&[exit.not(), trap.not()]);
    let jump = Bool::and(&[execute.clone(), resumes]);
    let next = jump.ite(&counter.bvadd(delta), &counter);
    let preserved = Bool::and(&[
        after.bvult(&remaining),
        next.eq(after.bvmul(stride).bvneg()),
    ]);
    Bool::and(&[
        relation,
        Bool::or(&[
            exhaustion.xor(trap),
            enter.xor(execute),
            repeat.xor(&jump),
            Bool::and(&[jump, preserved.not()]),
        ]),
    ])
}

#[test]
fn each_iteration_preserves_the_bound_or_exits_before_the_next_body() {
    unsat(
        "bounded loop counter invariant, final trap, exit and decreasing rank",
        counterexample(&word(1), &word(1)),
    );
    // A double increment must break the induction step.
    assert_eq!(
        solver_for(counterexample(&word(1), &word(2))).check(),
        SatResult::Sat
    );
}

#[test]
fn every_scaled_counter_retains_the_last_guard_and_decreases() {
    let stride = BV::new_const("stride", 17).zero_ext(47);
    unsat(
        "private byte stride preserves the bound",
        counterexample(&stride, &stride),
    );
    assert_eq!(
        solver_for(counterexample(&stride, &word(1))).check(),
        SatResult::Sat
    );
}

#[test]
fn each_region_receives_a_fresh_aligned_interval() {
    // Independent induction on one repeated site. No requirement of a
    // nonempty snapshot. The base can follow arbitrary constant data.
    use z3::ast::Int;
    let base = Int::new_const("first_byte");
    let words = Int::new_const("words");
    let stride = Int::new_const("step_words");
    let n = Int::new_const("bound");
    let i = Int::new_const("index");
    let j = Int::new_const("later_index");
    let displacement = &stride * 8;
    let reference = &base + &i * &displacement;
    let counter = (&i - &n) * &displacement;
    let address = &base + &n * &displacement + counter;
    // The last possible occurrence (guard or body) must end within
    // memory. The packed capacity therefore cannot change on addition.
    let end = &base + &j * &displacement;
    let packed = &words * (1u64 << 32) + &address;
    let expected = &words * (1u64 << 32) + &reference;
    unsat(
        "same capacity and fresh interval for each reachable occurrence",
        Bool::and(&[
            base.ge(0),
            base.modulo(8).eq(0),
            words.ge(0),
            stride.ge(1),
            words.le(&stride),
            n.le(64),
            i.ge(0),
            j.gt(&i),
            j.le(&n),
            (&end + &words * 8).lt(1u64 << 32),
            Bool::or(&[
                address.lt(0),
                address.modulo(8).ne(0),
                packed.ne(expected),
                (&address + &words * 8).gt(&end),
            ]),
        ]),
    );
}

fn replay(bytes: &[u8], args: [u64; 3]) -> Result<u64, wasmi::Error> {
    use wasmi::{Engine, Linker, Store};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "run")
        .unwrap();
    let [a, b, n] = args.map(|v| v as i64);
    run.call(&mut store, (a, b, n)).map(|v| v as u64)
}

#[test]
fn an_earlier_snapshot_survives_all_later_iterations() {
    // A two-word array at byte 0, then 16 bytes per guard including
    // the last one and 16 bytes per body. Preserve the first update.
    let add = "x=x.wrapping_add(b);".repeat(26);
    let body = format!(
        "let mut row=[a,b]; let mut saved=row;let mut i=0u32;let mut x=a;
        #[bounded(3)] while {{ let test=[i,n]; test[0]<test[1] }} {{
            {add}
            row[0]=x;
            if i==0 {{ saved=row; }}
            i+=1;
        }}
        saved[0]"
    );
    let mut bytes = compile("a:u32,b:u32,n:u32", "u32", &body);
    let capacity = 2i64 << 32;
    let sites = check_shape(&bytes, 3, 32, &[capacity + 16, capacity + 32]);
    let args = ["a", "b", "n"].map(|name| BV::new_const(name, 64));
    let [a, b, n] = args.each_ref().map(|x| x.extract(63, 32));
    let in_domain = Bool::and(&args.each_ref().map(|x| x.extract(31, 0).eq(u32v(4))));
    let x = a.bvadd(b.bvmul(u32v(26)));
    let word = n.eq(u32v(0)).ite(&a, &x).concat(u32v(4));
    let trap = Bool::or(&[in_domain.not(), n.bvugt(u32v(3))]);
    let mismatch = |wasm: &[u8]| {
        inequivalence(
            Module::parse(wasm).run("run", &args),
            Outcome {
                word: word.clone(),
                trap: trap.clone(),
            },
        )
    };
    // Separate the trap region (all invalid tags or counts above the
    // bound) and each possible live trip count. No input word is omitted.
    let violation = mismatch(&bytes);
    require_unsat(
        "invalid snapshot arguments and exhausted iteration bounds",
        memory_solver_for(Bool::and(&[trap.clone(), violation.clone()])),
    );
    for count in 0..=3 {
        require_unsat(
            &format!("distinct snapshots for trip count {count}"),
            memory_solver_for(Bool::and(&[
                in_domain.clone(),
                n.eq(u32v(count)),
                violation.clone(),
            ])),
        );
    }
    // Removing only the back edge makes the first update the
    // last one. Count four should have trapped at the final guard.
    let mut once = bytes.clone();
    let mut jumps = vec![];
    for item in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Op::Br { relative_depth: 1 }, pc) = op.unwrap() {
                    jumps.push(pc);
                }
            }
        }
    }
    let [jump] = jumps.as_slice() else {
        panic!("expected one back edge")
    };
    assert_eq!(&once[*jump..*jump + 2], &[0x0c, 1]);
    once[*jump..*jump + 2].copy_from_slice(&[0x01, 0x01]); // nop, nop
    let changed = Module::parse(&once).run("run", &args);
    let witness = memory_solver_for(Bool::and(&[
        in_domain,
        n.eq(u32v(4)),
        changed.trap.not(),
        changed.word.eq(&word),
    ]));
    assert_eq!(witness.check(), SatResult::Sat);
    let model = witness.get_model().unwrap();
    let values = args
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap());
    assert!(replay(&bytes, values).is_err());
    assert_eq!(
        replay(&once, values).unwrap(),
        model.eval(&word, true).unwrap().as_u64().unwrap()
    );

    // Replace local.get with i64.const -32. Every body now writes
    // through the last body's slot. Find and execute a legal witness.
    let original = bytes.clone();
    let pc = sites[1];
    assert_eq!(bytes[pc], 0x20);
    assert!(bytes[pc + 1] < 128);
    bytes[pc..pc + 2].copy_from_slice(&[0x42, 0x60]);
    let solver = memory_solver_for(Bool::and(&[trap.not(), mismatch(&bytes)]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let values = args
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap());
    let correct = model.eval(&word, true).unwrap().as_u64().unwrap();
    assert_eq!(replay(&original, values).unwrap(), correct);
    assert_ne!(replay(&bytes, values).unwrap(), correct);
}
