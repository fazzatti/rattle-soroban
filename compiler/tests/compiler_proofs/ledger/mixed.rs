//! Mixed raw and typed keys in the complete records guest. The request
//! theorem leaves reads unconstrained. A second theorem interprets the
//! emitted writes as an ordinary store for a read at a canonical u32 key.
use super::*;
use wasmparser::{Operator, Parser, Payload};
use z3::ast::Ast;

const SOURCE: &str = include_str!("../../parity/records/contract.rt");

fn records(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(
        bytes,
        &[
            ("m", "c", 4),
            ("m", "9", 3),
            ("m", "1", 2),
            ("v", "h", 3),
            ("v", "3", 1),
            ("v", "1", 2),
            ("b", "m", 3),
            ("v", "0", 3),
            ("v", "8", 1),
            ("l", "_", 3), // put_contract_data
            ("l", "0", 2), // has_contract_data
            ("l", "1", 2), // get_contract_data
            ("b", "8", 1), // bytes_len
            ("b", "3", 2), // bytes_new_from_linear_memory
            ("b", "o", 1), // bytes_to_string
            ("b", "f", 3), // bytes_slice
            ("v", "g", 2), // vec_new_from_linear_memory
        ],
    )
}

fn raw(name: &str) -> BV {
    BV::new_const(name, 64)
}

fn tagged(v: &BV, tag: u32) -> Bool {
    v.extract(31, 0).eq(u32v(tag))
}

fn number(n: u32) -> BV {
    u32v(n).concat(u32v(4))
}

fn inputs() -> [BV; 3] {
    ["key", "other", "n"].map(raw)
}

fn valid(key: &BV, n: &BV) -> Bool {
    Bool::and(&[tagged(key, 4), tagged(n, 4)])
}

fn request_violation(bytes: &[u8], args: &[BV; 3]) -> Bool {
    let [key, other, n] = args;
    let [first, second, has, get] = ["first", "second", "has", "get"].map(failed);
    let present = Bool::new_const("present");
    let value = raw("answer");
    let (out, events) = records(bytes).scripted(
        "replace",
        args,
        &[
            ack(9, &first),
            ack(9, &second),
            Reply {
                import: 10,
                word: flag(present.clone(), 64),
                trap: has.clone(),
            },
            Reply {
                import: 11,
                word: value.clone(),
                trap: get.clone(),
            },
        ],
    );
    let start = valid(key, n);
    let overwrite = Bool::and(&[start.clone(), first.not()]);
    let check = Bool::and(&[overwrite.clone(), second.not()]);
    let read = Bool::and(&[check.clone(), has.not(), present]);
    let success = Bool::and(&[read.clone(), get.not(), tagged(&value, 4)]);
    let lookup = [key.clone(), word(2)];
    Bool::or(&[
        mismatch(&events[0], &start, &[key.clone(), number(1), word(2)]),
        mismatch(&events[1], &overwrite, &[other.clone(), n.clone(), word(2)]),
        mismatch(&events[2], &check, &lookup),
        mismatch(&events[3], &read, &lookup),
        inequivalence(
            out,
            Outcome {
                word: value,
                trap: success.not(),
            },
        ),
    ])
}

#[test]
fn replace_checks_both_typed_inputs_before_put_and_forwards_every_raw_key() {
    unsat(
        "records.replace raw instance keys, call order, arbitrary replies and traps",
        request_violation(&artifact(SOURCE), &inputs()),
    );
}

// Only the *read* key is a canonical u32. Its unique immediate encoding
// can agree with the raw key only if the entire Val word agrees. Equality
// of two arbitrary object handles would instead require host inspection.
fn state_violation(bytes: &[u8], args: &[BV; 3]) -> Bool {
    let [key, other, n] = args;
    let ok = Bool::from_bool(false);
    let present = Bool::new_const("reply_present");
    let value = raw("reply_value");
    let (out, events) = records(bytes).scripted(
        "replace",
        args,
        &[
            ack(9, &ok),
            ack(9, &ok),
            Reply {
                import: 10,
                word: flag(present.clone(), 64),
                trap: ok.clone(),
            },
            Reply {
                import: 11,
                word: value.clone(),
                trap: ok,
            },
        ],
    );

    // Constrain the replies by the actual requests, never by the desired
    // result. A preexisting entry may have any value and presence flag.
    let mut exists = Bool::new_const("old_present");
    let mut stored = raw("old_value");
    for put in &events[..2] {
        let hits = |read: &Event| {
            Bool::and(&[
                put.enabled.clone(),
                put.args[0].eq(&read.args[0]),
                put.args[2].eq(&read.args[1]),
            ])
        };
        exists = Bool::or(&[exists, hits(&events[2])]);
        stored = hits(&events[3]).ite(&put.args[1], &stored);
    }
    let expected = other.eq(key).ite(n, &number(1));
    Bool::and(&[
        valid(key, n),
        events[2].enabled.implies(present.eq(&exists)),
        events[3].enabled.implies(value.eq(&stored)),
        inequivalence(out, total(expected)),
    ])
}

#[test]
fn a_successful_second_put_replaces_only_an_equal_inline_u32() {
    unsat(
        "records.replace last matching instance write wins",
        state_violation(&artifact(SOURCE), &inputs()),
    );
}

// Replace just the second put's raw operand with the typed operand. Leave
// checks of both u32 words intact, along with the value and storage domain.
fn retarget_second_put(bytes: &mut [u8]) {
    let mut index = 0;
    let mut export = None;
    let mut loads = vec![];
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::ImportSection(imports) => index += imports.count(),
            Payload::ExportSection(exports) => {
                export = exports
                    .into_iter()
                    .map(Result::unwrap)
                    .find(|x| x.name == "replace")
                    .map(|x| x.index);
            }
            Payload::CodeSectionEntry(body) => {
                if Some(index) == export {
                    let ops = body
                        .get_operators_reader()
                        .unwrap()
                        .into_iter_with_offsets()
                        .collect::<Result<Vec<_>, _>>()
                        .unwrap();
                    // Select the actual arguments of the second put. The
                    // raw key requires no validator at method entry.
                    for window in ops.windows(4) {
                        if let [(Operator::LocalGet { local_index: 1 }, at), (Operator::LocalGet { local_index: 2 }, _), (Operator::I64Const { value: 2 }, _), (Operator::Call { function_index: 9 }, _)] =
                            window
                        {
                            loads.push(*at);
                        }
                    }
                }
                index += 1;
            }
            _ => {}
        }
    }
    assert_eq!(loads.len(), 1);
    let at = loads[0];
    assert_eq!(&bytes[at..=at + 1], &[0x20, 1]);
    bytes[at + 1] = 0;
}

// Replay in a fresh store that interprets the actual Wasm requests.
// Both keys of this witness are inline integer words.
fn replay(bytes: &[u8], args: [u64; 3]) -> (u64, Vec<Vec<u64>>) {
    use wasmi::{Engine, Linker, Store, Val};
    #[derive(Default)]
    struct Storage {
        values: std::collections::BTreeMap<u64, u64>,
        calls: Vec<Vec<u64>>,
    }

    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::<Storage>::new(&engine);
    for import in module.imports() {
        let name = (import.module().to_owned(), import.name().to_owned());
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut caller, args, out| {
                    let data = caller.data_mut();
                    let words: Vec<_> = args.iter().map(|v| v.i64().unwrap() as u64).collect();
                    let result = match (name.0.as_str(), name.1.as_str(), words.as_slice()) {
                        ("l", "_", [key, value, 2]) => {
                            data.values.insert(*key, *value);
                            2
                        }
                        ("l", "0", [key, 2]) => u64::from(data.values.contains_key(key)),
                        ("l", "1", [key, 2]) => data.values[key],
                        _ => panic!("unexpected request {name:?} {words:?}"),
                    };
                    data.calls.push(words);
                    out[0] = Val::I64(result as i64);
                    Ok(())
                },
            )
            .unwrap();
    }
    let mut store = Store::new(&engine, Storage::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "replace")
        .unwrap();
    let [key, other, n] = args.map(|v| v as i64);
    let out = run.call(&mut store, (key, other, n)).unwrap();
    (out as u64, store.into_data().calls)
}

#[test]
fn retargeting_the_raw_put_overwrites_a_different_tag_in_wasmi() {
    let original = artifact(SOURCE);
    let mut changed = original.clone();
    retarget_second_put(&mut changed);
    let args = inputs();
    let solver = solver_for(state_violation(&changed, &args));
    // Same high half, different tags. Both words are valid Soroban values.
    solver.assert(args[1].eq(args[0].extract(63, 32).concat(u32v(5))));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = args.map(|a| model.eval(&a, true).unwrap().as_u64().unwrap());
    let [key, other, n] = input;
    let one = (1u64 << 32) | 4;
    assert_ne!(n, one);
    let trace = |second| {
        vec![
            vec![key, one, 2],
            vec![second, n, 2],
            vec![key, 2],
            vec![key, 2],
        ]
    };
    assert_eq!(replay(&original, input), (one, trace(other)));
    assert_eq!(replay(&changed, input), (n, trace(key)));
    assert_eq!(replay(&original, [key, key, n]), (n, trace(key)));
}

#[test]
fn the_request_oracle_detects_a_wrong_destination_even_with_identical_returns() {
    let original = artifact(SOURCE);
    let mut changed = original.clone();
    retarget_second_put(&mut changed);
    let args = inputs();
    let solver = solver_for(request_violation(&changed, &args));
    // A typed key and an arbitrary distinct u32. Both writes store one,
    // so the guest's return value alone cannot tell the programs apart.
    solver.assert(tagged(&args[0], 4));
    solver.assert(tagged(&args[1], 4));
    solver.assert(args[1].ne(&args[0]));
    solver.assert(args[2].eq(number(1)));
    solver.assert(Bool::new_const("present"));
    solver.assert(raw("answer").eq(number(1)));
    for op in ["first", "second", "has", "get"] {
        solver.assert(failed(op).not());
    }
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = args.map(|a| model.eval(&a, true).unwrap().as_u64().unwrap());
    let (before, calls) = replay(&original, input);
    let (after, mutated) = replay(&changed, input);
    assert_eq!(before, input[2]);
    assert_eq!(before, after);
    assert_eq!(calls[1][0], input[1]);
    assert_eq!(mutated[1][0], input[0]);
}

// Follow the static offsets supplied by the guest, checking both the
// encoded U32Val and the complete host-visible contents at the call.
fn offset(event: &Event, size: u32) -> u32 {
    let start = event.args[0].extract(63, 32).simplify().as_u64().unwrap();
    assert!(start + u64::from(size) <= 65_536);
    start as u32
}

fn handle(name: &str, tag: u32) -> BV {
    BV::new_const(name, 32).concat(u32v(tag))
}

// Distinct calls can allocate distinct handles for equal content. Return
// unconstrained words first. Then specialize only the ledger: String("Code")
// reads the string write, and slicing all four bytes reads the bytes write.
fn labels(module: &Module<'_>, coherent: bool) -> Bool {
    let code = raw("code");
    let n = raw("n");
    let length = raw("length");
    let literal = handle("literal", 72);
    let saved = handle("string_put", 73);
    let requested = handle("string_get", 73);
    let slice = handle("slice", 72);
    let pair = handle("tuple", 75);
    let (has_name, has_code, name_value, code_value) = if coherent {
        (
            Bool::from_bool(true),
            Bool::from_bool(true),
            n.clone(),
            number(7),
        )
    } else {
        (
            Bool::new_const("name_found"),
            Bool::new_const("code_found"),
            raw("name_value"),
            raw("code_value"),
        )
    };
    let replies = [
        (12, length.clone()),
        (13, literal.clone()),
        (14, saved.clone()),
        (9, word(2)),
        (9, word(2)),
        (14, requested.clone()),
        (10, flag(has_name.clone(), 64)),
        (11, name_value.clone()),
        (15, slice.clone()),
        (10, flag(has_code.clone(), 64)),
        (11, code_value.clone()),
        (16, pair.clone()),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (import, word))| Reply {
        import,
        word,
        trap: failed(&format!("call_{i}")),
    })
    .collect::<Vec<_>>();
    let (out, events) = module.scripted("label_keys", &[code.clone(), n.clone()], &replies);

    // The width of the first argument is queried before checking n.
    // A missing or malformed answer at either unwrap skips all later work.
    let text_at = offset(&events[1], 4);
    let tuple_at = offset(&events[11], 16);
    let arguments = [
        vec![code.clone()],
        vec![number(text_at), number(4)],
        vec![literal.clone()],
        vec![saved, n.clone(), word(0)],
        vec![code.clone(), number(7), word(0)],
        vec![literal],
        vec![requested.clone(), word(0)],
        vec![requested, word(0)],
        vec![code.clone(), number(0), number(4)],
        vec![slice.clone(), word(0)],
        vec![slice, word(0)],
        vec![number(tuple_at), number(2)],
    ];
    let mut live = tagged(&code, 72);
    let mut wrong = vec![];
    for (i, args) in arguments.iter().enumerate() {
        let guard = match i {
            1 => Bool::and(&[length.eq(number(4)), tagged(&n, 4)]),
            7 => has_name.clone(),
            8 => tagged(&name_value, 4),
            10 => has_code.clone(),
            11 => tagged(&code_value, 4),
            _ => Bool::from_bool(true),
        };
        live = Bool::and(&[live, guard]);
        wrong.push(mismatch(&events[i], &live, args));
        if i == 1 {
            for (j, b) in b"Code".iter().enumerate() {
                let actual = events[i]
                    .memory
                    .select(&u32v(text_at + j as u32))
                    .as_bv()
                    .unwrap();
                wrong.push(Bool::and(&[
                    live.clone(),
                    actual.ne(BV::from_u64(u64::from(*b), 8)),
                ]));
            }
        }
        if i == 11 {
            let ptr = u64::from(tuple_at);
            let bad = Bool::or(&[
                events[i].word_at(ptr).ne(&name_value),
                events[i].word_at(ptr + 8).ne(&code_value),
            ]);
            wrong.push(Bool::and(&[live.clone(), bad]));
        }
        live = Bool::and(&[live, replies[i].trap.not()]);
    }
    wrong.push(inequivalence(
        out,
        Outcome {
            word: pair,
            trap: live.not(),
        },
    ));
    Bool::or(&wrong)
}

#[test]
fn a_string_and_its_bytes_keep_distinct_temporary_keys_and_exact_payloads() {
    let bytes = artifact(SOURCE);
    let module = records(&bytes);
    unsat(
        "records.label_keys tags, length checks, host trace and tuple memory",
        labels(&module, false),
    );
    unsat(
        "records.label_keys string and byte views with consistent reads",
        labels(&module, true),
    );
}

#[test]
fn a_different_label_is_observable_even_if_the_constructor_traps() {
    let mut changed = artifact(SOURCE);
    let mut sites = vec![];
    for item in Parser::new(0).parse_all(&changed) {
        if let Payload::DataSection(reader) = item.unwrap() {
            for segment in reader {
                let segment = segment.unwrap();
                let at = segment.range.end - segment.data.len();
                for (i, text) in segment.data.windows(4).enumerate() {
                    if text == b"Code" {
                        sites.push(at + i);
                    }
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    changed[sites[0]] = b'c';
    let solver = solver_for(labels(&records(&changed), true));
    // The guest cannot reach the first write. Only the argument bytes
    // supplied on the failing request distinguish this mutation.
    solver.assert(failed("call_1"));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    for precondition in [
        tagged(&raw("code"), 72),
        raw("length").eq(number(4)),
        tagged(&raw("n"), 4),
        failed("call_0").not(),
    ] {
        assert_eq!(
            model.eval(&precondition, true).unwrap().as_bool(),
            Some(true)
        );
    }
}
