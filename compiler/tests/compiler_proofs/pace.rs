//! Link the order statistic, ABI, control-flow, ledger, memory and event
//! checks on a complete published example. Only the named imports may run.
use super::{ledger::mismatch, wasm::Reply, *};

const SOURCE: &str = include_str!("../../../examples/pace/pace.rt");

fn guest(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(
        bytes,
        &[
            ("a", "0", 1), // require_auth
            ("l", "0", 2), // has
            ("l", "1", 2), // get
            ("l", "_", 3), // put
            ("x", "1", 2), // publish
            ("v", "g", 2), // vector from guest memory
        ],
    )
}

fn reply(import: usize, value: &BV, trap: &Bool) -> Reply {
    Reply {
        import,
        word: value.clone(),
        trap: trap.clone(),
    }
}

fn laps() -> [BV; 5] {
    std::array::from_fn(|i| BV::new_const(format!("lap_{i}"), 64))
}

fn invalid(value: &BV, tag: u32) -> Bool {
    value.extract(31, 0).ne(u32v(tag))
}

fn bad_laps(xs: &[BV; 5]) -> Bool {
    Bool::or(&xs.each_ref().map(|x| invalid(x, 4)))
}

#[test]
fn the_third_smallest_value_including_ties_is_returned_for_all_five_words() {
    let bytes = artifact(SOURCE);
    let laps = laps();
    let out = guest(&bytes).run("middle", &laps);
    let candidate = out.word.extract(63, 32);
    // Independent order statistic. No min, max or sorting network.
    let count = |below| {
        laps.iter().fold(u32v(0), |n, value| {
            let x = value.extract(63, 32);
            let strict = if below {
                x.bvult(&candidate)
            } else {
                x.bvugt(&candidate)
            };
            n.bvadd(flag(strict, 32))
        })
    };
    let wrong = Bool::or(&[
        invalid(&out.word, 4),
        count(true).bvugt(u32v(2)),
        count(false).bvugt(u32v(2)),
    ]);
    let invalid = bad_laps(&laps);
    unsat(
        "pace median with ties and ABI rejection",
        Bool::or(&[out.trap.xor(&invalid), Bool::and(&[invalid.not(), wrong])]),
    );
}

#[test]
fn the_public_read_uses_only_the_runner_and_fails_closed_on_an_invalid_old_time() {
    let bytes = artifact(SOURCE);
    let who = BV::new_const("runner", 64);
    let previous = BV::new_const("previous", 64);
    let present = Bool::new_const("present");
    let has = Bool::new_const("has_failure");
    let get = Bool::new_const("get_failure");
    let valid = invalid(&who, 77).not();
    let need = Bool::and(&[valid.clone(), has.not(), present.clone()]);
    let (out, trace) = guest(&bytes).scripted(
        "best",
        std::slice::from_ref(&who),
        &[
            reply(1, &flag(present.clone(), 64), &has),
            reply(2, &previous, &get),
        ],
    );
    let args = [who, word(1)];
    let trap = Bool::or(&[
        valid.not(),
        has,
        Bool::and(&[present.clone(), Bool::or(&[get, invalid(&previous, 4)])]),
    ]);
    unsat(
        "pace optional persistent lookup",
        Bool::or(&[
            mismatch(&trace[0], &valid, &args),
            mismatch(&trace[1], &need, &args),
            inequivalence(
                out,
                Outcome {
                    word: present.ite(&previous, &word(2)),
                    trap,
                },
            ),
        ]),
    );
}

fn record_violation(bytes: &[u8]) -> Bool {
    let module = guest(bytes);
    let who = BV::new_const("runner", 64);
    let times = laps();
    let prior = BV::new_const("old_best", 64);
    let topics = BV::new_const("topics_handle", 64);
    let exists = Bool::new_const("exists");
    let [auth, has, get, put, vector, publish] = ["auth", "has", "get", "put", "vector", "emit"]
        .map(|s| Bool::new_const(format!("failed_{s}")));
    let args: Vec<_> = std::iter::once(who.clone())
        .chain(times.iter().cloned())
        .collect();
    let (out, trace) = module.scripted(
        "record",
        &args,
        &[
            reply(0, &word(2), &auth),
            reply(1, &flag(exists.clone(), 64), &has),
            reply(2, &prior, &get),
            reply(3, &word(2), &put),
            reply(5, &topics, &vector),
            reply(4, &word(2), &publish),
        ],
    );
    // Use the separately checked pure export as the reference median.
    // Error words are contract returns. Host failures are Wasm traps.
    let median = module.run("middle", &times).word;
    let valid = Bool::and(&[invalid(&who, 77).not(), bad_laps(&times).not()]);
    let zero = Bool::or(&times.each_ref().map(|v| v.extract(63, 32).eq(u32v(0))));
    let lookup = Bool::and(&[valid.clone(), auth.not(), zero.not()]);
    let read = Bool::and(&[lookup.clone(), has.not(), exists.clone()]);
    let bad = Bool::or(&[invalid(&prior, 4), get]);
    let slower = median.extract(63, 32).bvuge(prior.extract(63, 32));
    let reject = Bool::and(&[exists.clone(), slower]);
    let save = Bool::and(&[
        lookup.clone(),
        has.not(),
        Bool::or(&[exists.not(), bad.not()]),
        reject.not(),
    ]);
    let make = Bool::and(&[save.clone(), put.not()]);
    let emit = Bool::and(&[make.clone(), vector.not()]);
    let trap = Bool::or(&[
        valid.not(),
        auth,
        Bool::and(&[lookup.clone(), has]),
        Bool::and(&[read.clone(), bad]),
        Bool::and(&[save.clone(), Bool::or(&[put, vector, publish])]),
    ]);
    let output = zero.ite(
        &word((1 << 32) | 3),
        &reject.ite(&word((2 << 32) | 3), &median),
    );
    let selector = [who.clone(), word(1)];
    let topic = word((((39 * 64 + 42) * 64 + 56) * 64 + 57) * 256 + 14); // small symbol "best"
    Bool::or(&[
        mismatch(&trace[0], &valid, std::slice::from_ref(&who)),
        mismatch(&trace[1], &lookup, &selector),
        mismatch(&trace[2], &read, &selector),
        mismatch(&trace[3], &save, &[who.clone(), median.clone(), word(1)]),
        mismatch(&trace[4], &make, &[word(4), word((2 << 32) | 4)]),
        Bool::and(&[
            make,
            Bool::or(&[trace[4].word_at(0).ne(topic), trace[4].word_at(8).ne(who)]),
        ]),
        mismatch(&trace[5], &emit, &[topics, median]),
        inequivalence(out, Outcome { word: output, trap }),
    ])
}

#[test]
fn only_an_authorized_improvement_writes_and_emits_in_order() {
    unsat(
        "pace authenticated record, six host failures and topic bytes",
        record_violation(&artifact(SOURCE)),
    );
}

#[test]
fn changing_the_actual_guest_to_allow_a_tie_yields_a_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = artifact(SOURCE);
    let mut offsets = vec![];
    for part in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = part.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I64GeU, offset) = op.unwrap() {
                    offsets.push(offset);
                }
            }
        }
    }
    assert_eq!(offsets.len(), 1);
    assert_eq!(bytes[offsets[0]], 0x5a);
    bytes[offsets[0]] = 0x56; // i64.gt_u
    let solver = solver_for(record_violation(&bytes));
    assert_eq!(solver.check(), SatResult::Sat);
}
