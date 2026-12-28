//! The host can fail each attempted request independently. Its read
//! need not echo the write. Only has_contract_data returns a canonical
//! Bool on success. Length replies can be arbitrary 64-bit words.
use super::*;

fn raw(name: &str) -> BV {
    BV::new_const(name, 64)
}

fn length(n: u64) -> BV {
    word((n << 32) | 4)
}

fn bytes(v: &BV) -> Bool {
    v.extract(31, 0).eq(u32v(72))
}

fn reply(import: usize, word: &BV, trap: &Bool) -> Reply {
    Reply {
        import,
        word: word.clone(),
        trap: trap.clone(),
    }
}

fn guest(store: &str) -> Vec<u8> {
    build(
        "key:BytesN<2>,value:BytesN<4>)->bool",
        &format!("reads {{ {store}[key] }} modifies {{ {store}[key] }}"),
        &format!(
            "let p=e.storage().{store}();
            p.set(&key.to_array(),&value.to_array());
            let item=p.get::<_,[u8;4]>(&key);
            item.is_some()"
        ),
    )
}

fn disagreement(wasm: &[u8], domain: u64) -> Bool {
    let m = Module::with_imports(
        wasm,
        &[("b", "8", 1), ("l", "_", 3), ("l", "0", 2), ("l", "1", 2)],
    );
    let args = ["key", "value"].map(raw);
    let [key, value] = &args;
    let stored = raw("stored");
    let present = Bool::new_const("present");
    let [klen, vlen, slen] = ["k_len", "v_len", "stored_len"].map(raw);
    let [k, v, put, has, get, s] = ["k", "v", "put", "has", "get", "s"].map(failed);
    let (actual, events) = m.scripted(
        "run",
        &args,
        &[
            reply(0, &klen, &k),
            reply(0, &vlen, &v),
            ack(1, &put),
            reply(2, &flag(present.clone(), 64), &has),
            reply(3, &stored, &get),
            reply(0, &slen, &s),
        ],
    );
    let inspect_key = bytes(key);
    let inspect_value = Bool::and(&[
        inspect_key.clone(),
        k.not(),
        klen.eq(length(2)),
        bytes(value),
    ]);
    let write = Bool::and(&[inspect_value.clone(), v.not(), vlen.eq(length(4))]);
    let probe = Bool::and(&[write.clone(), put.not()]);
    let checked = Bool::and(&[probe.clone(), has.not()]);
    let fetch = Bool::and(&[checked.clone(), present.clone()]);
    let inspect_stored = Bool::and(&[fetch.clone(), get.not(), bytes(&stored)]);
    let accepted = Bool::and(&[inspect_stored.clone(), s.not(), slen.eq(length(4))]);
    let absent = Bool::and(&[checked, present.not()]);
    let address = [key.clone(), word(domain)];
    Bool::or(&[
        mismatch(&events[0], &inspect_key, std::slice::from_ref(key)),
        mismatch(&events[1], &inspect_value, std::slice::from_ref(value)),
        mismatch(
            &events[2],
            &write,
            &[key.clone(), value.clone(), word(domain)],
        ),
        mismatch(&events[3], &probe, &address),
        mismatch(&events[4], &fetch, &address),
        mismatch(&events[5], &inspect_stored, &[stored]),
        inequivalence(
            actual,
            Outcome {
                word: flag(present, 64),
                trap: Bool::or(&[absent, accepted]).not(),
            },
        ),
    ])
}

#[test]
fn array_storage_keeps_the_key_value_and_domain_and_checks_a_hit_before_is_some() {
    for (store, domain) in [("temporary", 0), ("persistent", 1), ("instance", 2)] {
        unsat(
            &format!("local byte arrays in {store}"),
            disagreement(&guest(store), domain),
        );
    }
}

fn change_read_literal(wasm: &mut [u8], get: u32, original: i64, changed: i64) {
    use wasm_encoder::{Encode, Instruction};
    use wasmparser::{Operator as Op, Parser, Payload};
    let mut found = None;
    for p in Parser::new(0).parse_all(wasm) {
        let Payload::CodeSectionEntry(body) = p.unwrap() else {
            continue;
        };
        let mut after_get = false;
        for pair in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            let (op, at) = pair.unwrap();
            if matches!(op, Op::Call { function_index } if function_index == get) {
                after_get = true;
            } else if after_get && matches!(op, Op::I64Const { value } if value == original) {
                assert!(found.replace(at).is_none());
                break;
            }
        }
    }
    let offset = found.unwrap();
    let [expected, wrong] = [original, changed].map(|n| {
        let mut encoded = vec![];
        Instruction::I64Const(n).encode(&mut encoded);
        encoded
    });
    let site = &mut wasm[offset..offset + expected.len()];
    assert_eq!(&*site, expected.as_slice());
    site.copy_from_slice(&wrong);
}

#[test]
fn accepting_a_different_width_only_on_the_storage_read_is_observable() {
    let mut wasm = guest("persistent");
    // Width five has the same signed LEB length as width four.
    change_read_literal(&mut wasm, 3, (4 << 32) | 4, (5 << 32) | 4);
    let solver = solver_for(disagreement(&wasm, 1));
    solver.assert(raw("stored_len").eq(length(5)));
    assert_eq!(solver.check(), SatResult::Sat);
}

fn update(condition: &str) -> Vec<u8> {
    build(
        "key:u32,fallback:BytesN<4>,accept:bool)->bool",
        "reads { persistent[key] } modifies { persistent[key] }",
        &format!(
            "let p=e.storage().persistent();
            let changed=p.try_update::<_,[u8;4],Error>(&key, |old| {{
                if {condition} {{ Ok(old.unwrap_or(fallback.to_array())) }}
                else {{ Err(Error::from_contract_error(7)) }}
            }});
            changed.is_ok()"
        ),
    )
}

fn update_mismatch(wasm: &[u8]) -> Bool {
    let m = Module::with_imports(
        wasm,
        &[("b", "8", 1), ("l", "0", 2), ("l", "1", 2), ("l", "_", 3)],
    );
    let args = ["id", "default", "commit"].map(raw);
    let [key, fallback, commit] = &args;
    let stored = raw("previous");
    let present = Bool::new_const("exists");
    let [flen, slen] = ["default_len", "previous_len"].map(raw);
    let [check, has, get, read, put] = ["default", "has", "get", "read", "put"].map(failed);
    let (out, events) = m.scripted(
        "run",
        &args,
        &[
            reply(0, &flen, &check),
            reply(1, &flag(present.clone(), 64), &has),
            reply(2, &stored, &get),
            reply(0, &slen, &read),
            ack(3, &put),
        ],
    );
    let check_default = Bool::and(&[key.extract(31, 0).eq(u32v(4)), bytes(fallback)]);
    let probe = Bool::and(&[
        check_default.clone(),
        check.not(),
        flen.eq(length(4)),
        commit.bvule(word(1)),
    ]);
    let checked = Bool::and(&[probe.clone(), has.not()]);
    let load = Bool::and(&[checked.clone(), present.clone()]);
    let inspect = Bool::and(&[load.clone(), get.not(), bytes(&stored)]);
    let available = Bool::or(&[
        Bool::and(&[checked, present.not()]),
        Bool::and(&[inspect.clone(), read.not(), slen.eq(length(4))]),
    ]);
    let write = Bool::and(&[available.clone(), commit.eq(word(1))]);
    let address = [key.clone(), word(1)];
    let new_value = present.ite(&stored, fallback);
    Bool::or(&[
        mismatch(&events[0], &check_default, std::slice::from_ref(fallback)),
        mismatch(&events[1], &probe, &address),
        mismatch(&events[2], &load, &address),
        mismatch(&events[3], &inspect, &[stored]),
        mismatch(&events[4], &write, &[key.clone(), new_value, word(1)]),
        inequivalence(
            out,
            Outcome {
                word: commit.clone(),
                trap: Bool::or(&[available.not(), Bool::and(&[write, put])]),
            },
        ),
    ])
}

#[test]
fn try_update_decodes_before_the_callback_and_writes_only_the_successful_array() {
    unsat(
        "checked fixed array callback and guarded set",
        update_mismatch(&update("accept")),
    );
    let solver = solver_for(update_mismatch(&update("!accept")));
    solver.assert(raw("commit").eq(word(0)));
    assert_eq!(solver.check(), SatResult::Sat);
}

// The outer unwrap requires the key. Only a present Void means
// successful None. All other values must pass the fixed bytes check.
fn optional_mismatch(wasm: &[u8]) -> Bool {
    let m = Module::with_imports(wasm, &[("l", "0", 2), ("l", "1", 2), ("b", "8", 1)]);
    let [key, stored, len] = ["key", "optional", "opt_len"].map(raw);
    let present = Bool::new_const("exists");
    let [has, get, size] = ["has", "get", "size"].map(failed);
    let (out, events) = m.scripted(
        "run",
        std::slice::from_ref(&key),
        &[
            reply(0, &flag(present.clone(), 64), &has),
            reply(1, &stored, &get),
            reply(2, &len, &size),
        ],
    );
    let valid = key.extract(31, 0).eq(u32v(4));
    let load = Bool::and(&[valid.clone(), has.not(), present]);
    let fetched = Bool::and(&[load.clone(), get.not()]);
    let empty = Bool::and(&[fetched.clone(), stored.eq(word(2))]);
    let inspect = Bool::and(&[fetched, bytes(&stored)]);
    let some = Bool::and(&[inspect.clone(), size.not(), len.eq(length(4))]);
    let address = [key, word(0)];
    Bool::or(&[
        mismatch(&events[0], &valid, &address),
        mismatch(&events[1], &load, &address),
        mismatch(&events[2], &inspect, &[stored]),
        inequivalence(
            out,
            Outcome {
                word: flag(some.clone(), 64),
                trap: Bool::or(&[empty, some]).not(),
            },
        ),
    ])
}

#[test]
fn a_stored_void_is_a_hit_without_a_bytes_length_request() {
    let mut wasm = build(
        "key:u32)->bool",
        "reads {temporary[key]}",
        "e.storage().temporary().get::<_,Option<[u8;4]>>(&key).unwrap().is_some()",
    );
    unsat(
        "required storage key with an optional byte array",
        optional_mismatch(&wasm),
    );
    // The wrong sentinel would send a present Void to the Bytes check.
    change_read_literal(&mut wasm, 1, 2, 3);
    let solver = solver_for(optional_mismatch(&wasm));
    solver.assert(raw("optional").eq(word(2)));
    assert_eq!(solver.check(), SatResult::Sat);
}

#[test]
fn only_a_missing_entry_allocates_the_default_array() {
    for lookup in [
        "let data=p.get::<_,[u8;4]>(&k).unwrap_or_default();",
        "let saved=p.get::<_,[u8;4]>(&k); let data=saved.unwrap_or_default();",
    ] {
        let bytes = build(
            "k:u32)->Bytes",
            "reads { persistent[k] }",
            &format!("let p=e.storage().persistent(); {lookup} Bytes::from_slice(&e,&data)"),
        );
        let m = Module::with_imports(
            &bytes,
            &[("l", "0", 2), ("l", "1", 2), ("b", "8", 1), ("b", "3", 2)],
        );
        let k = raw("k");
        let present = Bool::new_const("hit");
        let [has, get, width, create] = ["has", "get", "length", "new"].map(failed);
        let [item, n] = ["item", "n"].map(raw);
        let fresh = BV::new_const("default", 32).concat(u32v(72));
        let (out, events) = m.scripted(
            "run",
            std::slice::from_ref(&k),
            &[
                reply(0, &flag(present.clone(), 64), &has),
                reply(1, &item, &get),
                reply(2, &n, &width),
                reply(3, &fresh, &create),
            ],
        );
        let valid = k.extract(31, 0).eq(u32v(4));
        let hit = Bool::and(&[valid.clone(), has.not(), present.clone()]);
        let miss = Bool::and(&[valid.clone(), has.not(), present.not()]);
        let size = Bool::and(&[hit.clone(), get.not(), item.extract(31, 0).eq(u32v(72))]);
        let ok = Bool::or(&[
            Bool::and(&[size.clone(), width.not(), n.eq(length(4))]),
            Bool::and(&[miss.clone(), create.not()]),
        ]);
        let key = [k, word(1)];
        unsat(
            lookup,
            Bool::or(&[
                mismatch(&events[0], &valid, &key),
                mismatch(&events[1], &hit, &key),
                mismatch(&events[2], &size, std::slice::from_ref(&item)),
                mismatch(&events[3], &miss, &[length(0), length(4)]),
                events[3].word_at(0).extract(31, 0).ne(u32v(0)),
                inequivalence(
                    out,
                    Outcome {
                        word: present.ite(&item, &fresh),
                        trap: ok.not(),
                    },
                ),
            ]),
        );
    }
}
