//! The emitted adapter accepts a BytesObject. Its length is a full u32,
//! and its first 33 bytes are arbitrary. Host errors are independent.
//! Derive the six-bit table from the pinned protocol implementation,
//! without referencing the encoder or the compiler's symbolic semantics.
use super::super::{
    compile, extensions_module, inequivalence, ledger::mismatch, solver_for, unsat,
};
use super::*;
use soroban_env_common::Symbol;
use z3::SatResult;

fn fixture() -> Vec<u8> {
    compile(
        "e: Env",
        "Symbol",
        r#"let name = "MiX_42"; Symbol::new(&e, name)"#,
    )
}

// A zero digit is never valid. The SDK's one-byte encodings give a
// table over all 256 byte values, including embedded NUL and high bytes.
fn digit(input: &BV) -> BV {
    let mut value = word(0);
    let mut count = 0;
    for i in 0..=u8::MAX {
        if let Ok(code) = Symbol::try_from_small_bytes(&[i]) {
            let payload = code.as_val().get_payload();
            assert_eq!(payload & 255, 14);
            assert!((1..=63).contains(&(payload >> 8)));
            value = input
                .eq(BV::from_u64(i.into(), 8))
                .ite(&word(payload >> 8), &value);
            count += 1;
        }
    }
    assert_eq!(count, 63);
    value
}

fn uval(n: &BV) -> BV {
    n.concat(u32v(4))
}

fn disagreement(bytes: &[u8]) -> Bool {
    let module = Module::with_imports(
        bytes,
        &[("b", "3", 2), ("b", "8", 1), ("b", "1", 4), ("b", "j", 2)],
    );
    // The fixture's sole unary function with this host trace is the
    // runtime encoder. Start at its boundary, independently of literals.
    let ids = module
        .functions
        .iter()
        .enumerate()
        .filter_map(|(id, (arity, body))| {
            let calls = body
                .get_operators_reader()
                .unwrap()
                .into_iter()
                .filter_map(|op| {
                    if let Op::Call { function_index } = op.unwrap() {
                        Some(function_index)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            (*arity == 1 && calls == [1, 2, 3]).then_some(id)
        })
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 1);
    let n = BV::new_const("name_length", 32);
    let input = (0..33)
        .map(|i| BV::new_const(format!("byte_{i}"), 8))
        .collect::<Vec<_>>();
    let bytes_obj = BV::new_const("bytes_id", 32).concat(u32v(72));
    let symbol = BV::new_const("symbol_id", 32).concat(u32v(74));
    let failed = |name: &str| Bool::new_const(format!("{name}_failed"));
    let length_error = failed("length");
    let copy_error = failed("copy");
    let create_error = failed("symbol");
    let replies = [
        Reply {
            import: 1,
            word: uval(&n),
            trap: length_error.clone(),
        },
        Reply {
            import: 2,
            word: word(2),
            trap: copy_error.clone(),
        },
        Reply {
            import: 3,
            word: symbol.clone(),
            trap: create_error.clone(),
        },
    ];
    let mut script = Script {
        replies: &replies,
        events: vec![],
        memory: module.initial.clone(),
        registers: vec![],
        too_long: vec![],
        host_copy: Some((1, &input)),
    };
    let always = Bool::from_bool(true);
    let actual = module.evaluate(
        ids[0],
        vec![bytes_obj.clone()],
        0,
        always.clone(),
        &mut script,
    );
    let [length, copy, new] = script.events.as_slice() else {
        panic!("unexpected host trace")
    };
    let addr = copy.args[2].extract(63, 32).simplify().as_u64().unwrap();
    assert!(addr + 33 <= 65536);
    let ptr = uval(&u32v(addr as u32));
    let count = n.bvule(u32v(32)).ite(&n, &u32v(33));
    let ready = Bool::and(&[length_error.not(), copy_error.not()]);

    let mut small = n.bvule(u32v(9));
    let mut payload = word(0);
    for (i, byte) in input.iter().take(9).enumerate() {
        let code = digit(byte);
        let used = n.bvugt(u32v(i as u32));
        small = Bool::and(&[small, used.implies(code.ne(word(0)))]);
        payload = used.ite(&payload.bvmul(word(64)).bvadd(&code), &payload);
    }
    let short_word = payload.bvmul(word(256)).bvadd(word(14));
    let host = Bool::and(&[ready.clone(), small.not()]);
    let expected = Outcome {
        word: small.ite(&short_word, &symbol),
        trap: Bool::or(&[ready.not(), Bool::and(&[host.clone(), create_error])]),
    };
    let mut wrong = script.too_long;
    wrong.extend([
        mismatch(length, &always, std::slice::from_ref(&bytes_obj)),
        mismatch(
            copy,
            &length_error.not(),
            &[bytes_obj, word(4), ptr.clone(), uval(&count)],
        ),
        mismatch(new, &host, &[ptr, uval(&count)]),
        inequivalence(actual, expected),
    ]);
    // Check the exact characters observed by the fallback, including
    // the 33rd byte on the protocol's overlength rejection path.
    for (i, byte) in input.iter().enumerate() {
        let observed = new
            .memory
            .select(&u32v(addr as u32 + i as u32))
            .as_bv()
            .unwrap();
        wrong.push(Bool::and(&[
            host.clone(),
            n.bvugt(u32v(i as u32)),
            observed.ne(byte),
        ]));
    }
    Bool::or(&wrong).simplify()
}

#[test]
fn every_byte_sequence_takes_the_sdk_symbol_path() {
    unsat(
        "Symbol::new encoding, fallback and host aborts",
        disagreement(&fixture()),
    );
}

#[test]
fn shifting_the_lowercase_alphabet_changes_an_immediate_symbol() {
    let mut bytes = fixture();
    let mut offsets = vec![];
    for item in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Op::I64Const { value: 59 }, offset) = op.unwrap() {
                    offsets.push(offset + 1);
                }
            }
        }
    }
    assert_eq!(offsets.len(), 1);
    let at = offsets[0];
    assert_eq!(bytes[at], 59);
    bytes[at] = 58;
    let solver = solver_for(disagreement(&bytes));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let length = model
        .eval(&BV::new_const("name_length", 32), true)
        .unwrap()
        .as_u64()
        .unwrap();
    assert!((1..=9).contains(&length));
    let name = (0..length)
        .map(|i| {
            model
                .eval(&BV::new_const(format!("byte_{i}"), 8), true)
                .unwrap()
                .as_u64()
                .unwrap() as u8
        })
        .collect::<Vec<_>>();
    assert!(Symbol::try_from_small_bytes(&name).is_ok());
    assert!(name.iter().any(u8::is_ascii_lowercase));
}

// Exercise the complete public entry in the paired guest, including the
// input validator, the caller of the runtime encoder and the tuple writer.
// Pin the imports of the entire module. Only five may occur in this export.
const APPROVAL: &str = "approval_tag";
const BAD: &[u8] = b"-authorize";

fn approve_word() -> u64 {
    Symbol::try_from_small_bytes(b"authorize")
        .unwrap()
        .as_val()
        .get_payload()
}

fn pointer(e: &Event, arg: usize, len: usize) -> u32 {
    let ptr = e.args[arg].extract(63, 32).simplify().as_u64().unwrap();
    assert!(ptr + len as u64 <= 65_536);
    ptr as u32
}

fn bad_name(e: &Event, enabled: &Bool, text: &[BV]) -> Bool {
    let at = pointer(e, 0, text.len());
    let mut wrong = vec![mismatch(
        e,
        enabled,
        &[uval(&u32v(at)), uval(&u32v(text.len() as u32))],
    )];
    for (i, ch) in text.iter().enumerate() {
        let byte = e.memory.select(&u32v(at + i as u32)).as_bv().unwrap();
        wrong.push(Bool::and(&[enabled.clone(), byte.ne(ch)]));
    }
    Bool::or(&wrong)
}

struct Approval {
    wrong: Bool,
    input: BV,
    replay: Bool,
}

fn approval(bytes: &[u8]) -> Approval {
    let module = extensions_module(bytes);
    let input = BV::new_const("approval_argument", 64);
    let malformed = input.eq(word(1));
    let valid = input.bvule(word(1));
    let object = |name: &str, tag| BV::new_const(name, 32).concat(u32v(tag));
    let data = object("bytes", 72);
    let sym = object("symbol", 74);
    let result = object("tuple", 75);
    let [allocate, length, copy, create, pack] =
        ["literal", "length", "copy", "new", "pack"].map(Bool::new_const);
    let text = BAD
        .iter()
        .map(|&b| BV::from_u64(b.into(), 8))
        .collect::<Vec<_>>();
    let n = uval(&u32v(text.len() as u32));
    let replies = [
        Reply {
            import: 2,
            word: data.clone(),
            trap: allocate.clone(),
        },
        Reply {
            import: 6,
            word: n.clone(),
            trap: length.clone(),
        },
        Reply {
            import: 5,
            word: word(2),
            trap: copy.clone(),
        },
        Reply {
            import: 10,
            word: sym.clone(),
            trap: create.clone(),
        },
        Reply {
            import: 26,
            word: result.clone(),
            trap: pack.clone(),
        },
    ];
    let mut script = Script {
        replies: &replies,
        events: vec![],
        memory: module.initial.clone(),
        registers: vec![],
        too_long: vec![],
        host_copy: Some((2, &text)),
    };
    let actual = module.evaluate(
        module.exports[APPROVAL] - module.imports.len(),
        vec![input.clone()],
        0,
        Bool::from_bool(true),
        &mut script,
    );
    let [literal, size, move_bytes, new, tuple] = script.events.as_slice() else {
        panic!("unexpected approval trace");
    };
    let ready = Bool::and(&[valid.clone(), allocate.not()]);
    let inspect = Bool::and(&[ready.clone(), malformed.clone()]);
    let copying = Bool::and(&[inspect.clone(), length.not()]);
    let creating = Bool::and(&[copying.clone(), copy.not()]);
    // Check even a hypothetical successful object response. The real
    // protocol rejects the '-' in BAD, as exercised by the paired hosts.
    let packing = Bool::or(&[
        Bool::and(&[ready, malformed.not()]),
        Bool::and(&[creating.clone(), create.not()]),
    ]);
    let expected = Outcome {
        word: result.clone(),
        trap: Bool::or(&[packing.not(), pack.clone()]),
    };
    let dst = pointer(move_bytes, 2, text.len());
    let out = pointer(tuple, 0, 16);
    let mut wrong = script.too_long;
    wrong.extend([
        inequivalence(actual, expected),
        bad_name(literal, &valid, &text),
        mismatch(size, &inspect, std::slice::from_ref(&data)),
        mismatch(
            move_bytes,
            &copying,
            &[data.clone(), word(4), uval(&u32v(dst)), n],
        ),
        bad_name(new, &creating, &text),
        Bool::and(&[creating, new.args[0].ne(uval(&u32v(dst)))]),
        mismatch(tuple, &packing, &[uval(&u32v(out)), uval(&u32v(2))]),
        Bool::and(&[
            packing.clone(),
            tuple
                .word_at(out.into())
                .ne(malformed.ite(&sym, &word(approve_word()))),
        ]),
        Bool::and(&[
            packing,
            tuple.word_at(u64::from(out) + 8).ne(flag(malformed, 64)),
        ]),
    ]);
    Approval {
        wrong: Bool::or(&wrong).simplify(),
        input,
        // Fix only the negative control to the concrete host script.
        replay: Bool::and(&[
            allocate.not(),
            length.not(),
            copy.not(),
            create,
            pack.not(),
            data.eq(word(DATA)),
            result.eq(word(RESULT)),
        ]),
    }
}

#[test]
fn approval_preserves_the_successful_symbol_and_its_tuple_after_a_failing_alternative() {
    let bytes = super::super::artifact(include_str!("../parity/extensions/contract.rt"));
    let claim = approval(&bytes);
    unsat("extensions.approval_tag", claim.wrong);
}

const DATA: u64 = (1 << 32) | 72;
const RESULT: u64 = (2 << 32) | 75;

// Replay only the imports of this method. Every other guest import
// must remain unreachable. A successful BAD construction is not allowed
// in this concrete script.
fn replay_approval(bytes: &[u8], input: u64) -> bool {
    use wasmi::{Engine, Linker, Store, Val};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::<Vec<usize>>::new(&engine);
    for (id, import) in module.imports().enumerate() {
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut caller, args, out| {
                    caller.data_mut().push(id);
                    let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
                    let raw = |i: usize| args[i].i64().unwrap() as u64;
                    let number = |i| {
                        assert_eq!(raw(i) as u32, 4);
                        (raw(i) >> 32) as usize
                    };
                    let response = match id {
                        2 | 10 => {
                            let start = number(0);
                            assert_eq!(&memory.data(&caller)[start..start + number(1)], BAD);
                            if id == 10 {
                                return Err(wasmi::Error::new("invalid symbol"));
                            }
                            DATA
                        }
                        6 => {
                            assert_eq!(raw(0), DATA);
                            ((BAD.len() as u64) << 32) | 4
                        }
                        5 => {
                            assert_eq!((raw(0), number(1), number(3)), (DATA, 0, BAD.len()));
                            memory.write(&mut caller, number(2), BAD).unwrap();
                            2
                        }
                        26 => {
                            assert_eq!(number(1), 2);
                            let mut tuple = [0; 16];
                            memory.read(&caller, number(0), &mut tuple).unwrap();
                            assert_eq!(tuple[..8], approve_word().to_le_bytes());
                            assert_eq!(tuple[8..], 0u64.to_le_bytes());
                            RESULT
                        }
                        _ => panic!("unexpected import {id}"),
                    };
                    out[0] = Val::I64(response as i64);
                    Ok(())
                },
            )
            .unwrap();
    }
    let mut store = Store::new(&engine, vec![]);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<i64, i64>(&store, APPROVAL)
        .unwrap();
    match run.call(&mut store, input as i64) {
        Ok(handle) => {
            assert_eq!(handle as u64, RESULT);
            assert_eq!(store.data(), &[2, 26]);
            true
        }
        Err(e) => {
            assert!(e.to_string().contains("invalid symbol"), "{e}");
            assert_eq!(store.data(), &[2, 6, 5, 10]);
            false
        }
    }
}

#[test]
fn reversing_the_approval_branch_changes_the_observed_host_request() {
    let bytes = super::super::artifact(include_str!("../parity/extensions/contract.rt"));
    let module = extensions_module(&bytes);
    let entry = &module.functions[module.exports[APPROVAL] - module.imports.len()].1;
    let sites = entry
        .get_operators_reader()
        .unwrap()
        .into_iter_with_offsets()
        .filter_map(|op| match op.unwrap() {
            (Op::I32WrapI64, offset) => Some(offset),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(sites.len(), 1);
    let mut changed = bytes.clone();
    let site = sites[0];
    assert_eq!(changed[site], 0xa7);
    changed[site] = 0x50; // i64.eqz in place of i32.wrap_i64
    let claim = approval(&changed);
    let solver = solver_for(Bool::and(&[claim.wrong, claim.replay]));
    assert_eq!(solver.check(), SatResult::Sat);
    let input = solver
        .get_model()
        .unwrap()
        .eval(&claim.input, true)
        .unwrap()
        .as_u64()
        .unwrap();
    assert!(input <= 1);
    assert_eq!(replay_approval(&bytes, input), input == 0);
    assert_eq!(replay_approval(&changed, input), input == 1);
}
