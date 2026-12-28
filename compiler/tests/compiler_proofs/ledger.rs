//! Check raw protocol-30 imports independently of the compiler catalog.
//! The host may either trap or answer each enabled call. Observe the
//! argument words even on failure. Rollback is a separate host property.
use super::*;
use wasm::{Event, Reply};

#[path = "ledger/byte_arrays.rs"]
mod byte_arrays;
#[path = "ledger/mixed.rs"]
mod mixed;
#[path = "ledger/words.rs"]
mod words;

pub(super) fn mismatch(event: &Event, enabled: &Bool, args: &[BV]) -> Bool {
    assert_eq!(event.args.len(), args.len());
    let wrong = Bool::or(
        &event
            .args
            .iter()
            .zip(args)
            .map(|(x, y)| x.ne(y))
            .collect::<Vec<_>>(),
    );
    Bool::or(&[
        event.enabled.xor(enabled),
        Bool::and(&[event.enabled.clone(), wrong]),
    ])
}

fn build(signature: &str, rules: &str, body: &str) -> Vec<u8> {
    artifact(&format!(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub struct State;
        #[contractimpl] impl State {{
            pub fn run(e:Env,{signature} {rules} {{ {body} }}
        }}"#
    ))
}

fn failed(name: &str) -> Bool {
    Bool::new_const(format!("{name}_failed"))
}

fn ack(index: usize, trap: &Bool) -> Reply {
    Reply {
        import: index,
        word: word(2),
        trap: trap.clone(),
    }
}

fn write_obligation(bytes: &[u8], domain: u64) -> Bool {
    let who = BV::new_const("who", 64);
    let value = BV::new_const("value", 64);
    let auth = failed("require_auth");
    let write = failed("put");
    let valid = Bool::and(&[
        who.extract(31, 0).eq(u32v(77)),
        value.extract(31, 0).eq(u32v(4)),
    ]);
    let authorized = Bool::and(&[valid.clone(), auth.not()]);
    let module = Module::with_imports(bytes, &[("a", "0", 1), ("l", "_", 3)]);
    let (out, events) = module.scripted(
        "run",
        &[who.clone(), value.clone()],
        &[ack(0, &auth), ack(1, &write)],
    );
    let trap = Bool::or(&[valid.not(), auth, write]);
    Bool::or(&[
        mismatch(&events[0], &valid, std::slice::from_ref(&who)),
        mismatch(&events[1], &authorized, &[who, value.clone(), word(domain)]),
        inequivalence(out, Outcome { word: value, trap }),
    ])
}

#[test]
fn no_write_before_successful_authentication_on_the_same_key() {
    for (domain, id) in [("temporary", 0), ("persistent", 1), ("instance", 2)] {
        let bytes = build(
            "who:Address,value:u32)->u32",
            &format!("requires_auth {{ who }} modifies {{ {domain}[who] }}"),
            &format!("who.require_auth(); e.storage().{domain}().set(&who,&value); value"),
        );
        unsat(
            &format!("authorize then set {domain}"),
            write_obligation(&bytes, id),
        );
    }
}

#[test]
fn a_conditional_deletion_is_inactive_on_the_skipped_arm() {
    let bytes = build(
        "who:Address,enabled:bool)",
        "requires_auth { if enabled { who } } modifies { instance[who] }",
        "if enabled { who.require_auth(); e.storage().instance().remove(&who); }",
    );
    let who = BV::new_const("who", 64);
    let enabled = BV::new_const("enabled", 64);
    let auth = failed("require_auth");
    let delete = failed("delete");
    let valid = Bool::and(&[who.extract(31, 0).eq(u32v(77)), enabled.bvule(word(1))]);
    let attempt = Bool::and(&[valid.clone(), enabled.eq(word(1))]);
    let after = Bool::and(&[attempt.clone(), auth.not()]);
    let module = Module::with_imports(&bytes, &[("a", "0", 1), ("l", "2", 2)]);
    let (out, events) = module.scripted(
        "run",
        &[who.clone(), enabled],
        &[ack(0, &auth), ack(1, &delete)],
    );
    let trap = Bool::or(&[
        valid.not(),
        Bool::and(&[attempt.clone(), Bool::or(&[auth, delete])]),
    ]);
    unsat(
        "conditional instance delete",
        Bool::or(&[
            mismatch(&events[0], &attempt, std::slice::from_ref(&who)),
            mismatch(&events[1], &after, &[who, word(2)]),
            inequivalence(
                out,
                Outcome {
                    word: word(2),
                    trap,
                },
            ),
        ]),
    );
}

#[test]
fn lookup_uses_the_selected_domain_and_validates_the_answer() {
    for (domain, id) in [("temporary", 0), ("persistent", 1), ("instance", 2)] {
        let bytes = build(
            "key:u32,fallback:u32)->u32",
            &format!("reads {{ {domain}[key] }}"),
            &format!("e.storage().{domain}().get::<_,u32>(&key).unwrap_or(fallback)"),
        );
        let key = BV::new_const("key", 64);
        let fallback = BV::new_const("fallback", 64);
        let value = BV::new_const("host_value", 64);
        let present = Bool::new_const("present");
        let has = failed("has");
        let get = failed("get");
        let valid = Bool::and(&[
            key.extract(31, 0).eq(u32v(4)),
            fallback.extract(31, 0).eq(u32v(4)),
        ]);
        let need = Bool::and(&[valid.clone(), has.not(), present.clone()]);
        let response = Reply {
            import: 0,
            word: flag(present.clone(), 64),
            trap: has.clone(),
        };
        let read = Reply {
            import: 1,
            word: value.clone(),
            trap: get.clone(),
        };
        let module = Module::with_imports(&bytes, &[("l", "0", 2), ("l", "1", 2)]);
        let (out, events) =
            module.scripted("run", &[key.clone(), fallback.clone()], &[response, read]);
        let bad = value.extract(31, 0).ne(u32v(4));
        let trap = Bool::or(&[
            valid.not(),
            has,
            Bool::and(&[present.clone(), Bool::or(&[get, bad])]),
        ]);
        let operands = [key, word(id)];
        unsat(
            &format!("lookup {domain} with fallback"),
            Bool::or(&[
                mismatch(&events[0], &valid, &operands),
                mismatch(&events[1], &need, &operands),
                inequivalence(
                    out,
                    Outcome {
                        word: present.ite(&value, &fallback),
                        trap,
                    },
                ),
            ]),
        );
    }
}

#[test]
fn changing_the_emitted_storage_domain_is_detected() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = build(
        "who:Address,value:u32)->u32",
        "requires_auth { who } modifies { persistent[who] }",
        "who.require_auth(); e.storage().persistent().set(&who,&value); value",
    );
    let mut sites = vec![];
    for payload in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I64Const { value: 1 }, pos) = op.unwrap() {
                    sites.push(pos);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    bytes[sites[0] + 1] = 0;
    let solver = solver_for(write_obligation(&bytes, 1));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    assert!(!model
        .eval(&failed("require_auth"), true)
        .unwrap()
        .as_bool()
        .unwrap());
}

// A host read may return any 64-bit Val word, in particular Void (2).
// Validate the adapter's memory before the independent vector oracle
// returns the discriminant. A successful Void read must report presence.
fn presence_bytes() -> Vec<u8> {
    build(
        "key:u32)->bool",
        "reads { instance[key] }",
        "e.storage().instance().get::<_,Val>(&key).is_some()",
    )
}

fn presence_obligation(bytes: &[u8]) -> Bool {
    let module = Module::with_imports(
        bytes,
        &[("l", "0", 2), ("l", "1", 2), ("v", "1", 2), ("v", "g", 2)],
    );
    let key = BV::new_const("key", 64);
    let value = BV::new_const("answer", 64);
    let handle = BV::new_const("pair_handle", 32).concat(u32v(75));
    let present = Bool::new_const("present");
    let [has, get, pack, load] = ["has", "get", "pack", "load"].map(failed);
    let valid = key.extract(31, 0).eq(u32v(4));
    let read = Bool::and(&[valid.clone(), has.not(), present.clone()]);
    let encode = Bool::and(&[
        valid.clone(),
        has.not(),
        Bool::or(&[present.not(), get.not()]),
    ]);
    let decode = Bool::and(&[encode.clone(), pack.not()]);
    let found = flag(present.clone(), 64);
    let payload = present.ite(&value, &word(2));
    let (actual, events) = module.scripted(
        "run",
        std::slice::from_ref(&key),
        &[
            Reply {
                import: 0,
                word: found.clone(),
                trap: has,
            },
            Reply {
                import: 1,
                word: value,
                trap: get,
            },
            Reply {
                import: 3,
                word: handle.clone(),
                trap: pack,
            },
            Reply {
                import: 2,
                word: found.clone(),
                trap: load.clone(),
            },
        ],
    );
    let storage = [key, word(2)];
    let memory = Bool::or(&[
        events[2].word_at(0).ne(&found),
        events[2].word_at(8).ne(&payload),
    ]);
    let expected = Outcome {
        word: found,
        trap: Bool::or(&[decode.not(), load]),
    };
    Bool::or(&[
        mismatch(&events[0], &valid, &storage),
        mismatch(&events[1], &read, &storage),
        mismatch(&events[2], &encode, &[word(4), u32v(2).concat(u32v(4))]),
        Bool::and(&[encode, memory]),
        mismatch(&events[3], &decode, &[handle, word(4)]),
        inequivalence(actual, expected),
    ])
}

#[test]
fn storage_presence_is_independent_of_the_returned_val_word() {
    unsat(
        "stored Void and missing values have distinct discriminants",
        presence_obligation(&presence_bytes()),
    );
}

#[test]
fn storage_presence_detects_a_cleared_discriminant_for_a_present_void() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = presence_bytes();
    let mut sites = vec![];
    for payload in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            let mut previous = None;
            for item in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (op, offset) = item.unwrap();
                if let (Some(site), Operator::Else) = (previous, &op) {
                    sites.push(site);
                }
                previous = matches!(op, Operator::I64Const { value: 1 }).then_some(offset);
            }
        }
    }
    assert_eq!(sites.len(), 1);
    // Turn the flag on the successful read arm into false. The word
    // holding the stored Void and every host call remain unchanged.
    bytes[sites[0] + 1] = 0;
    let solver = solver_for(presence_obligation(&bytes));
    solver.assert(Bool::new_const("present"));
    solver.assert(BV::new_const("answer", 64).eq(word(2)));
    for event in ["has", "get", "pack", "load"] {
        solver.assert(failed(event).not());
    }
    assert_eq!(solver.check(), SatResult::Sat);
}

#[test]
fn eager_object_defaults_run_after_a_successful_lookup_even_on_a_hit() {
    for (ty, constructor, import, tag) in [
        ("Bytes", "Bytes::new(&e)", ("b", "4", 0), 72),
        ("Vec<u32>", "Vec::new(&e)", ("v", "_", 0), 75),
        ("Map<u32,u32>", "Map::new(&e)", ("m", "_", 0), 76),
        // First value outside the immediate range on either side.
        ("u64", "72057594037927936u64", ("i", "_", 1), 64),
        ("i64", "-36028797018963969i64", ("i", "1", 1), 65),
    ] {
        let wasm = build(
            &format!("k:u32)->{ty}"),
            "reads { persistent[k] }",
            &format!("e.storage().persistent().get::<_,{ty}>(&k).unwrap_or({constructor})"),
        );
        let module = Module::with_imports(&wasm, &[("l", "0", 2), ("l", "1", 2), import]);
        let [has, get, new] = ["has", "get", "new"].map(failed);
        let key = BV::new_const("key", 64);
        let hit = Bool::new_const("hit");
        let read = BV::new_const("reply", 64);
        let fresh = BV::new_const("relative", 32).concat(u32v(tag));
        let (actual, calls) = module.scripted(
            "run",
            std::slice::from_ref(&key),
            &[
                Reply {
                    import: 0,
                    word: flag(hit.clone(), 64),
                    trap: has.clone(),
                },
                Reply {
                    import: 1,
                    word: read.clone(),
                    trap: get.clone(),
                },
                Reply {
                    import: 2,
                    word: fresh.clone(),
                    trap: new.clone(),
                },
            ],
        );
        let valid = key.extract(31, 0).eq(u32v(4));
        let found = Bool::and(&[valid.clone(), has.not(), hit.clone()]);
        let mut accepts = read.extract(31, 0).eq(u32v(tag));
        if matches!(tag, 64 | 65) {
            accepts = Bool::or(&[
                accepts,
                read.extract(7, 0).eq(BV::from_u64(u64::from(tag - 58), 8)),
            ]);
        }
        let decoded = Bool::and(&[get.not(), accepts]);
        let eager = Bool::and(&[valid.clone(), has.not(), hit.implies(&decoded)]);
        let args = [key, word(1)];
        unsat(
            &format!("ordered storage default for {ty}"),
            Bool::or(&[
                mismatch(&calls[0], &valid, &args),
                mismatch(&calls[1], &found, &args),
                match tag {
                    64 => mismatch(&calls[2], &eager, &[word(1 << 56)]),
                    65 => mismatch(&calls[2], &eager, &[word((-(1_i64 << 55) - 1) as u64)]),
                    _ => calls[2].enabled.xor(&eager),
                },
                inequivalence(
                    actual,
                    Outcome {
                        word: hit.ite(&read, &fresh),
                        trap: Bool::or(&[eager.not(), new]),
                    },
                ),
            ]),
        );
    }
}
