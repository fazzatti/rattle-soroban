//! Run actual inlined adapters at their final local indices. No guest
//! imports, compiler templates or logical slot metadata enter the oracle.
use super::*;
use wasmparser::{BlockType, ExternalKind, Operator as Op, Parser, Payload};

fn body(bytes: &[u8]) -> Vec<(Op<'_>, usize)> {
    let mut run = None;
    let mut bodies = Vec::new();
    for piece in Parser::new(0).parse_all(bytes) {
        match piece.unwrap() {
            Payload::ExportSection(exports) => {
                for entry in exports {
                    let e = entry.unwrap();
                    if e.name == "run" {
                        assert_eq!(e.kind, ExternalKind::Func);
                        run = Some(e.index as usize);
                    }
                }
            }
            Payload::CodeSectionEntry(f) => bodies.push(f),
            _ => {}
        }
    }
    // Module::parse has already rejected all imports.
    bodies[run.unwrap()]
        .get_operators_reader()
        .unwrap()
        .into_iter_with_offsets()
        .collect::<Result<_, _>>()
        .unwrap()
}

struct Frame {
    rhs: u32,
    operand: usize,
    result: u32,
    write: usize,
    read: usize,
}

// The original left argument stays on the stack. The right one is
// saved across its decode, and the checked wide result lives across
// the trap branch. Require this shape in the export, not just anywhere
// in the module (the pre-optimization helper would also have a tee).
fn frame(ops: &[(Op<'_>, usize)], operation: Op<'_>) -> Frame {
    // A product may exceed u32::MAX. The untagged difference lies
    // between -u32::MAX and u32::MAX so only a negative result fails.
    // Insist on the exact signedness and limit emitted for each case.
    let (limit, compare) = match operation {
        Op::I64Mul => (4_294_967_295, Op::I64GtU),
        Op::I64Sub => (0, Op::I64LtS),
        _ => panic!("expected a checked product or difference"),
    };
    let mut sites = ops.windows(14).filter_map(|window| {
        let [
            (Op::LocalSet { local_index: rhs }, _),
            (Op::I64Const { value: 32 }, _),
            (Op::I64ShrU, _),
            (Op::LocalGet { local_index: from }, operand),
            (Op::I64Const { value: 32 }, _),
            (Op::I64ShrU, _),
            (op, _),
            (Op::LocalTee { local_index: result }, write),
            (Op::I64Const { value: bound }, _),
            (test, _),
            (Op::If { blockty: BlockType::Empty }, _),
            (Op::Unreachable, _),
            (Op::End, _),
            (Op::LocalGet { local_index: to }, read),
        ] = window else { return None };
        if *op != operation {
            return None;
        }
        assert_eq!(*bound, limit);
        assert_eq!(*test, compare);
        assert_eq!(rhs, from);
        assert_eq!(result, to);
        assert_ne!(rhs, result);
        assert!(*rhs >= 4 && *result >= 4);
        Some(Frame {
            rhs: *rhs,
            operand: *operand,
            result: *result,
            write: *write,
            read: *read,
        })
    });
    let site = sites.next().expect("missing checked frame in run");
    assert!(sites.next().is_none());
    site
}

// The mutations touch only a decoded local instruction and preserve
// the immediate width. The independent module reader revalidates Wasm.
fn redirect(code: &mut [u8], pc: usize, opcode: u8, from: u32, to: u32) {
    assert!(from < 128 && to < 128 && from != to);
    assert_eq!(&code[pc..pc + 2], &[opcode, from as u8]);
    code[pc + 1] = to as u8;
}

fn execute(bytes: &[u8], args: [u64; 4]) -> Option<u64> {
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance
        .get_typed_func::<(i64, i64, i64, i64), i64>(&store, "run")
        .unwrap();
    let [a, b, c, d] = args.map(|n| n as i64);
    run.call(&mut store, (a, b, c, d)).ok().map(|n| n as u64)
}

fn distinguish(original: &[u8], mutant: &[u8], inputs: &[BV; 4], when: Bool, traps: bool) {
    let before = Module::parse(original).run("run", inputs);
    let after = Module::parse(mutant).run("run", inputs);
    let difference = if traps {
        after.trap.clone()
    } else {
        Bool::and(&[after.trap.not(), before.word.ne(&after.word)])
    };
    let solver = solver_for(Bool::and(&[when, before.trap.not(), difference]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let value = |v: &BV| model.eval(v, true).unwrap().as_u64().unwrap();
    let args = inputs.each_ref().map(value);
    let expected = Some(value(&before.word));
    let changed = (!traps).then(|| value(&after.word));
    assert_ne!(expected, changed);
    assert_eq!(execute(original, args), expected);
    assert_eq!(execute(mutant, args), changed);
}

fn raw(name: &str) -> BV {
    BV::new_const(name, 64)
}

#[test]
fn branch_frames_reuse_scratch_but_preserve_the_selected_state_and_live_arguments() {
    let wasm = compile(
        "take:bool,x:u32,y:u32,d:i32",
        "u32",
        r#"
        let raw=d as u32;
        let mut state=x;
        let amount=if take {
            state=x ^ raw;
            x * y
        } else {
            raw - y
        };
        (amount ^ state).wrapping_add(y)
    "#,
    );
    let inputs = ["take", "x", "y", "d"].map(raw);
    let [take, x, y, d] = &inputs;
    let active = take.eq(word(1));
    let invalid = Bool::or(&[
        take.bvugt(word(1)),
        x.extract(31, 0).ne(u32v(4)),
        y.extract(31, 0).ne(u32v(4)),
        d.extract(31, 0).ne(u32v(5)),
    ]);
    let product = unpack(x, false).bvmul(unpack(y, false));
    let [x, y, d] = [x, y, d].map(|v| v.extract(63, 32));
    let state = active.ite(&x.bvxor(&d), &x);
    let amount = active.ite(&product.extract(31, 0), &d.bvsub(&y));
    let overflow = active.ite(&fits_word(&product, false).not(), &d.bvult(&y));
    prove(
        "branch-local multiplication and subtraction, distinct typed inputs",
        &wasm,
        &inputs,
        Outcome {
            word: amount.bvxor(&state).bvadd(&y).concat(u32v(4)),
            trap: Bool::or(&[invalid, overflow]),
        },
    );
    let ops = body(&wasm);
    let mul = frame(&ops, Op::I64Mul);
    let sub = frame(&ops, Op::I64Sub);
    assert_eq!((mul.rhs, mul.result), (sub.rhs, sub.result));

    // Misallocate the product temporary over y. The check itself
    // still uses the right product, but the final wrapping add loses y.
    let mut aliased = wasm.clone();
    redirect(&mut aliased, mul.write, 0x22, mul.result, 2);
    redirect(&mut aliased, mul.read, 0x20, mul.result, 2);
    distinguish(
        &wasm,
        &aliased,
        &inputs,
        Bool::and(&[active.clone(), x.bvule(u32v(65535)), y.bvule(u32v(65535))]),
        false,
    );

    // A bad reversed argument move subtracts x instead of y. A live
    // input exists on which only the altered call underflows.
    let mut moved = wasm.clone();
    redirect(&mut moved, sub.operand, 0x20, sub.rhs, 1);
    distinguish(&wasm, &moved, &inputs, active.not(), true);
}

#[test]
fn two_live_loop_counters_precede_the_reused_debit_frame() {
    let args = "rows:u32,cols:u32,balance:u32,debit:u32";
    let source = r#"
        let mut left=balance;
        let mut i=0u32;
        #[bounded(2)] while i<rows {
            let mut j=0u32;
            #[bounded(2)] while j<cols {
                left -= debit;
                j=j.wrapping_add(1);
            }
            i=i.wrapping_add(1);
        }
        left
    "#;
    let fast = compile(args, "u32", source);
    // min returns a source operand without normalizing its low half.
    // Exercise the general subtraction frame as well as the direct form.
    let wasm = compile(
        args,
        "u32",
        &source.replace("left -= debit;", "left -= debit.min(debit);"),
    );
    let inputs = ["rows", "cols", "balance", "debit"].map(raw);
    let invalid = Bool::or(&inputs.each_ref().map(|v| v.extract(31, 0).ne(u32v(4))));
    let [rows, cols, balance, debit] = inputs.each_ref().map(|v| unpack(v, false));
    // On a successful run each dimension used is 0, 1 or 2.
    // Four u32 debits fit in a u64. Nonnegative debits make an
    // intermediate underflow equivalent to total cost > balance.
    let cost = |count: &BV, amount: &BV| {
        count.eq(word(0)).ite(
            &word(0),
            &count.eq(word(1)).ite(amount, &amount.bvadd(amount)),
        )
    };
    let spent = cost(&rows, &cost(&cols, &debit));
    let trap = Bool::or(&[
        invalid,
        rows.bvugt(word(2)),
        Bool::and(&[rows.ne(word(0)), cols.bvugt(word(2))]),
        spent.bvugt(&balance),
    ]);
    for (name, artifact) in [("unpacked", &wasm), ("tagged", &fast)] {
        let mismatch = inequivalence(
            Module::parse(artifact).run("run", &inputs),
            Outcome {
                word: balance.bvsub(&spent).extract(31, 0).concat(u32v(4)),
                trap: trap.clone(),
            },
        );
        bitvector_unsat(
            &format!("nested final guards and {name} checked debit, arbitrary input words"),
            mismatch,
        );
    }
    // The normalized back edge admits an unsigned comparison of whole
    // words. Signed comparison rejects a valid debit from a high balance.
    let tagged = body(&fast);
    let mut sites = tagged.windows(4).filter_map(|w| match w {
        [(Op::I64LtU, pc), (
            Op::If {
                blockty: BlockType::Empty,
            },
            _,
        ), (Op::Unreachable, _), (Op::End, _)] => Some(*pc),
        _ => None,
    });
    let at = sites.next().expect("missing normalized debit comparison");
    assert!(sites.next().is_none());
    let mut changed = fast.clone();
    assert_eq!(changed[at], 0x54);
    changed[at] = 0x53;
    distinguish(
        &fast,
        &changed,
        &inputs,
        Bool::and(&[rows.eq(word(2)), cols.eq(word(1)), debit.eq(word(1))]),
        true,
    );

    let ops = body(&wasm);
    let sub = frame(&ops, Op::I64Sub);
    let counters = ops
        .windows(3)
        .filter_map(|w| match w {
            [
                (Op::I64Const { value: -2 }, _),
                (Op::LocalSet { local_index }, _),
                (Op::Loop { .. }, pc),
            ] => Some((*local_index, *pc)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(outer, a), (inner, b)] = counters.as_slice() else {
        panic!("expected two counted loops")
    };
    assert!(*a < *b && *b < sub.operand);
    assert_ne!(outer, inner);
    // Both loops must still be active at the checked subtraction.
    let mut jumps = ops
        .iter()
        .filter_map(|(op, pc)| matches!(op, Op::Br { relative_depth: 1 }).then_some(*pc));
    assert!(sub.read < jumps.next().unwrap());
    assert_eq!(jumps.count(), 1);

    // The last debit runs while the two counters have distinct words.
    // Alias only the result reload so both mutated loops still terminate.
    for counter in [*outer, *inner] {
        assert!(counter < sub.rhs && counter < sub.result);
        let mut changed = wasm.clone();
        redirect(&mut changed, sub.read, 0x20, sub.result, counter);
        distinguish(
            &wasm,
            &changed,
            &inputs,
            Bool::and(&[
                rows.eq(word(2)),
                cols.eq(word(1)),
                balance.bvule(word(1024)),
                debit.bvugt(word(0)),
            ]),
            false,
        );
    }
}
