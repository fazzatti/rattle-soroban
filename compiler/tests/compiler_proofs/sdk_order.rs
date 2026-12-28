//! Check all three selected Bytes handles in the paired routing guest.
//! Host object identity need not reflect the order of byte contents.
use super::*;
use ledger::mismatch;
use wasm::Reply;
use z3::ast::Ast;

const SOURCE: &str = include_str!("../parity/routing/contract.rt");

fn routing(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(
        bytes,
        &[
            ("b", "i", 2),
            ("a", "1", 1),
            ("a", "7", 1),
            ("b", "n", 1),
            ("a", "2", 1),
            ("x", "7", 0),
            ("a", "4", 1),
            ("a", "5", 1),
            ("a", "8", 1),
            ("x", "3", 0),
            ("b", "8", 1),
            ("v", "1", 2),
            ("v", "3", 1),
            ("v", "8", 1),
            ("a", "6", 1),
            ("b", "m", 3),
            ("x", "0", 2), // 16: obj_cmp
            ("b", "j", 2),
            ("v", "0", 3),
            ("m", "c", 4),
            ("m", "9", 3),
            ("m", "1", 2),
            ("v", "g", 2), // 22: vec_new_from_linear_memory
        ],
    )
}

struct Trial {
    args: [BV; 3],
    ranks: [BV; 3],
    success: Bool,
    wrong: Bool,
}

fn compare(a: &BV, b: &BV) -> BV {
    a.bvult(b)
        .ite(&word(u64::MAX), &a.eq(b).ite(&word(0), &word(1)))
}

fn limit(bytes: &[u8]) -> Trial {
    let args = ["x", "low", "high"].map(|name| BV::new_const(name, 64));
    let [x, lo, hi] = &args;
    // Two bits can represent every total preorder of three objects.
    // An alias necessarily has equal contents. Distinct handles can tie.
    let ranks = ["value", "lower_bound", "upper_bound"].map(|name| BV::new_const(name, 2));
    let [rx, rl, rh] = &ranks;
    let consistent = Bool::and(&[
        x.eq(lo).implies(rx.eq(rl)),
        x.eq(hi).implies(rx.eq(rh)),
        lo.eq(hi).implies(rl.eq(rh)),
    ]);

    let below = rx.bvult(rl);
    let above = rx.bvugt(rh);
    let at_least_low = below.ite(lo, x);
    let bounds = compare(rl, rh);
    let comparisons = [
        bounds.clone(), // min
        bounds.clone(), // max
        bounds,         // clamp's precondition
        compare(rl, rx),
        compare(&below.ite(rl, rx), rh),
    ];
    let mut replies = comparisons
        .into_iter()
        .enumerate()
        .map(|(i, word)| Reply {
            import: 16,
            word,
            trap: Bool::new_const(format!("comparison_{i}_failed")),
        })
        .collect::<Vec<_>>();
    let tuple = BV::new_const("returned_vector", 32).concat(u32v(75));
    replies.push(Reply {
        import: 22,
        word: tuple.clone(),
        trap: Bool::new_const("packing_failed"),
    });
    let (out, events) = routing(bytes).scripted("limit", &args, &replies);

    let mut live = Bool::and(&args.each_ref().map(|arg| arg.extract(31, 0).eq(u32v(72))));
    let mut wrong = vec![];
    let pairs = [[lo, hi], [lo, hi], [lo, hi], [lo, x], [&at_least_low, hi]];
    for (i, [a, b]) in pairs.into_iter().enumerate() {
        wrong.push(mismatch(&events[i], &live, &[a.clone(), b.clone()]));
        live = Bool::and(&[live, replies[i].trap.not()]);
        if i == 2 {
            live = Bool::and(&[live, rl.bvule(rh)]);
        }
    }

    let pack = &events[5];
    let start = pack.args[0]
        .extract(63, 32)
        .simplify()
        .as_u64()
        .expect("static tuple address");
    assert!(start + 32 <= 65_536);
    wrong.push(mismatch(
        pack,
        &live,
        &[word((start << 32) | 4), word((4 << 32) | 4)],
    ));
    // Rust clamp selects the original receiver at either equal bound.
    // For ordered bounds min always picks lo and max always picks hi,
    // even when the two hold equal bytes behind different handles.
    let bounded = below.ite(lo, &above.ite(hi, x));
    let kept = flag(Bool::and(&[below.not(), above.not()]), 64);
    for (i, field) in [bounded, kept, word(1), word(1)].into_iter().enumerate() {
        wrong.push(Bool::and(&[
            live.clone(),
            pack.word_at(start + i as u64 * 8).ne(field),
        ]));
    }
    let success = Bool::and(&[live, replies[5].trap.not()]);
    wrong.push(inequivalence(
        out,
        Outcome {
            word: tuple,
            trap: success.not(),
        },
    ));
    Trial {
        args,
        ranks,
        success: Bool::and(&[consistent.clone(), success]),
        wrong: Bool::and(&[consistent, Bool::or(&wrong)]),
    }
}

#[test]
fn limit_preserves_handles_for_every_total_preorder_and_rejects_bad_bounds() {
    let trial = limit(&artifact(SOURCE));
    let [x, lo, hi] = &trial.args;
    let [rx, rl, rh] = &trial.ranks;
    for path in [
        rx.bvult(rl),
        Bool::and(&[rx.eq(rl), rl.bvult(rh)]),
        Bool::and(&[rl.bvult(rx), rx.bvult(rh)]),
        Bool::and(&[rx.eq(rh), rl.bvult(rh)]),
        rx.bvugt(rh),
        Bool::and(&[rx.eq(rl), rl.eq(rh)]),
    ] {
        let solver = solver_for(trial.success.clone());
        solver.assert(BV::distinct(&[x, lo, hi]));
        solver.assert(path);
        assert_eq!(solver.check(), SatResult::Sat);
    }
    let aliased = solver_for(trial.success);
    aliased.assert(x.eq(lo));
    aliased.assert(lo.eq(hi));
    assert_eq!(aliased.check(), SatResult::Sat);
    unsat(
        "routing.limit handle selection and request order",
        trial.wrong,
    );
}

// Change only the signed host comparison in the selected min/max
// helper. The bounds check uses a separate helper without a select.
fn reverse_tie(bytes: &mut [u8], min: bool) {
    use wasmparser::{Operator, Parser, Payload};
    let mut offsets = vec![];
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            let mut comparison = None;
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                match op.unwrap() {
                    (Operator::I64LeS, at) if min => comparison = Some(at),
                    (Operator::I64GtS, at) if !min => comparison = Some(at),
                    (Operator::Select, _) => offsets.extend(comparison.take()),
                    _ => {}
                }
            }
        }
    }
    assert_eq!(offsets.len(), 1);
    let at = offsets[0];
    assert_eq!(bytes[at], if min { 0x57 } else { 0x55 });
    bytes[at] = if min { 0x53 } else { 0x59 }; // lt_s or ge_s
}

// All three handles in this witness refer to equal byte strings. Wasmi
// receives equal comparison results and exposes the actual memory tuple.
fn replay(bytes: &[u8], args: [u64; 3]) -> [u64; 4] {
    use wasmi::{Engine, Linker, Store, Val};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::<(usize, Option<[u64; 4]>)>::new(&engine);
    for import in module.imports() {
        let compare = (import.module(), import.name()) == ("x", "0");
        let pack = (import.module(), import.name()) == ("v", "g");
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut caller, operands, out| {
                    let a = operands[0].i64().unwrap() as u64;
                    let b = operands[1].i64().unwrap() as u64;
                    if compare {
                        assert!(args.contains(&a) && args.contains(&b));
                        caller.data_mut().0 += 1;
                        out[0] = Val::I64(0);
                    } else {
                        assert!(pack && caller.data().0 == 5);
                        assert_eq!(a as u32, 4);
                        assert_eq!(b, (4 << 32) | 4);
                        let mem = caller.get_export("memory").unwrap().into_memory().unwrap();
                        let mut buf = [0; 32];
                        mem.read(&caller, (a >> 32) as usize, &mut buf).unwrap();
                        let tuple = std::array::from_fn(|i| {
                            u64::from_le_bytes(buf[8 * i..8 * i + 8].try_into().unwrap())
                        });
                        assert!(caller.data_mut().1.replace(tuple).is_none());
                        out[0] = Val::I64(75);
                    }
                    Ok(())
                },
            )
            .unwrap();
    }
    let mut store = Store::new(&engine, (0, None));
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let function = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "limit")
        .unwrap();
    let [x, lo, hi] = args.map(|a| a as i64);
    assert_eq!(function.call(&mut store, (x, lo, hi)).unwrap(), 75);
    assert_eq!(store.data().0, 5);
    store.data().1.unwrap()
}

#[test]
fn wrong_tie_breaks_change_the_returned_bytes_handle_even_when_contents_match() {
    let original = artifact(SOURCE);
    for min in [true, false] {
        let mut mutant = original.clone();
        reverse_tie(&mut mutant, min);
        let trial = limit(&mutant);
        let [x, lo, hi] = &trial.args;
        let [rx, rl, rh] = &trial.ranks;
        let solver = solver_for(trial.wrong.clone());
        solver.assert(trial.success);
        solver.assert(BV::distinct(&[x, lo, hi]));
        solver.assert(rx.eq(rl));
        solver.assert(rl.eq(rh));
        assert_eq!(solver.check(), SatResult::Sat);
        let model = solver.get_model().unwrap();
        let args = trial
            .args
            .each_ref()
            .map(|v| model.eval(v, true).unwrap().as_u64().unwrap());
        let [x, lo, hi] = args;
        assert_eq!(replay(&original, args), [x, 1, 1, 1]);
        let changed = if min { [hi, 0, 0, 1] } else { [lo, 0, 1, 0] };
        assert_eq!(replay(&mutant, args), changed);
        unsat(
            "unchanged strict orders",
            Bool::and(&[trial.wrong, BV::distinct(&[rx, rl, rh])]),
        );
    }
}
