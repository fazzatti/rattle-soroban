//! Decode a Result whose Ok arm can itself carry an error-tagged Val.
//! The first serialization forwards the original word unchanged. On
//! re-entry only an exact declared contract error can be reclassified.
use super::*;
use ledger::mismatch;
use wasm::Reply;
use wasmparser::{Operator, Parser, Payload};

#[path = "typed_reply/guards.rs"]
mod guards;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracterror,Env,Error,IntoVal,TryIntoVal,Val};
#[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
pub enum PriceError { Expired = 3 }
type Reply = Result<Val,PriceError>;
#[contract] pub struct Kernel;
#[contractimpl] impl Kernel {
    pub fn probe(e:Env, raw:Val)->bool reads {} {
        let local:Reply = Ok(raw);
        let encoded:Val = local.into_val(&e);
        let decoded:Result<Reply,Error> = encoded.try_into_val(&e);
        decoded.is_ok()
    }
}"#;

const DECLARED: u64 = (3 << 32) | 3;

fn violation(bytes: &[u8], input: &BV) -> Bool {
    let module = Module::with_imports(bytes, &[("v", "1", 2), ("v", "g", 2)]);
    let tag = input.extract(7, 0);
    let error = tag.eq(BV::from_u64(3, 8));
    let known = input.eq(word(DECLARED));
    let accepted = Bool::or(&[error.not(), known.clone()]);
    let status = flag(accepted.clone(), 64);
    let handle = |name| BV::new_const(name, 32).concat(u32v(75));
    let local = handle("input_pair");
    let ok = handle("decoded_ok");
    let err = handle("decoded_error");
    let success = handle("success");
    let failure = handle("failure");
    let answer = accepted.ite(&success, &failure);
    // A read from the packed local pair can reissue a relative object
    // handle. An immediate Error must keep all its bits on this read.
    let object = Bool::and(&[
        tag.bvuge(BV::from_u64(64, 8)),
        tag.bvult(BV::from_u64(80, 8)),
    ]);
    let reissued = BV::new_const("payload_handle", 32).concat(tag.zero_ext(24));
    let loaded = object.ite(&reissued, input);
    // Each entry is one potential Wasm call, including the unreachable
    // projection of the local Err arm. Reads return the corresponding
    // words. Check every one of those words at the original write too.
    let pack = |guard: Bool, first: BV, second: BV, reply: &BV| {
        (
            guard,
            [word(4), word((2 << 32) | 4)],
            Some([first, second]),
            reply.clone(),
        )
    };
    let get = |enabled, pair: &BV, index: u64, reply| {
        (
            Bool::from_bool(enabled),
            [pair.clone(), word((index << 32) | 4)],
            None,
            reply,
        )
    };
    let yes = || Bool::from_bool(true);
    let calls = [
        pack(yes(), word(1), input.clone(), &local),
        get(true, &local, 0, word(1)),
        get(true, &local, 1, loaded.clone()),
        get(false, &local, 1, input.clone()),
        pack(error.not(), word(1), loaded, &ok),
        pack(known, word(0), input.clone(), &err),
        pack(accepted.clone(), word(1), error.ite(&err, &ok), &success),
        pack(accepted.not(), word(0), input.clone(), &failure),
        get(true, &answer, 0, status.clone()),
    ];
    let replies = calls
        .iter()
        .enumerate()
        .map(|(i, (_, _, memory, reply))| Reply {
            import: usize::from(memory.is_some()),
            word: reply.clone(),
            trap: Bool::new_const(format!("reply_failure_{i}")),
        })
        .collect::<Vec<_>>();
    let (actual, events) = module.scripted("probe", std::slice::from_ref(input), &replies);
    assert_eq!(events.len(), calls.len());
    let mut live = yes();
    let mut wrong = vec![];
    for ((event, reply), (guard, args, memory, _)) in events.iter().zip(&replies).zip(calls) {
        let enabled = Bool::and(&[live.clone(), guard.clone()]);
        wrong.push(mismatch(event, &enabled, &args));
        if let Some([bit, payload]) = memory {
            let differs = Bool::or(&[event.word_at(0).ne(bit), event.word_at(8).ne(payload)]);
            wrong.push(Bool::and(&[enabled, differs]));
        }
        live = Bool::and(&[live, guard.implies(reply.trap.not())]);
    }
    wrong.push(inequivalence(
        actual,
        Outcome {
            word: status,
            trap: live.not(),
        },
    ));
    Bool::or(&wrong)
}

#[test]
fn emitted_reply_checks_the_full_tagged_error() {
    let input = BV::new_const("reply_input", 64);
    unsat("SDK Ok(Val) re-entry", violation(&artifact(SOURCE), &input));
}

// A second engine derives all vec_get replies from what the guest
// actually placed in linear memory, with no assumed success status.
fn replay(bytes: &[u8], input: u64) -> u64 {
    use wasmi::{Caller, Engine, Linker, Store};
    type Objects = Vec<[i64; 2]>;
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            "v",
            "g",
            |mut caller: Caller<'_, Objects>, pos: i64, n: i64| {
                assert_eq!((pos, n), (4, (2 << 32) | 4));
                let mem = caller.get_export("memory").unwrap().into_memory().unwrap();
                let mut bytes = [0u8; 16];
                mem.read(&caller, 0, &mut bytes).unwrap();
                caller.data_mut().push([
                    i64::from_le_bytes(bytes[..8].try_into().unwrap()),
                    i64::from_le_bytes(bytes[8..].try_into().unwrap()),
                ]);
                ((caller.data().len() as i64) << 32) | 75
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "v",
            "1",
            |caller: Caller<'_, Objects>, handle: i64, index: i64| {
                assert_eq!((handle as u32, index as u32), (75, 4));
                caller.data()[(handle >> 32) as usize - 1][(index >> 32) as usize]
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Objects::new());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    instance
        .get_typed_func::<i64, i64>(&store, "probe")
        .unwrap()
        .call(&mut store, input as i64)
        .unwrap() as u64
}

#[test]
fn changing_the_accepted_code_or_category_admits_a_different_error() {
    let original = artifact(SOURCE);
    let mut sites = vec![];
    for payload in Parser::new(0).parse_all(&original) {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else {
            continue;
        };
        for op in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            if let (Operator::I64Const { value }, at) = op.unwrap() {
                if value as u64 == DECLARED {
                    sites.push(at + 1);
                }
            }
        }
    }
    // Keep the two decode checks consistent. The third copy is in the
    // other arm of the initial Ok construction, which must stay unused.
    assert_eq!(sites.len(), 3);
    assert_eq!(replay(&original, DECLARED), 1);
    assert_eq!(replay(&original, 2), 1);
    assert_eq!(replay(&original, (99 << 32) | 3), 0);
    for (index, delta, changed_word) in
        [(4, 0x10, (2u64 << 32) | 3), (1, 0x10, DECLARED | (8 << 8))]
    {
        let mut changed = original.clone();
        for site in &sites {
            assert_eq!(&original[*site..*site + 5], &[0x83, 0x80, 0x80, 0x80, 0x30]);
            changed[*site + index] ^= delta;
        }
        let input = BV::new_const("reply_witness", 64);
        let solver = solver_for(violation(&changed, &input));
        for i in 0..9 {
            solver.assert(Bool::new_const(format!("reply_failure_{i}")).not());
        }
        // Look for the newly accepted word, excluding the old declaration.
        solver.assert(input.ne(word(DECLARED)));
        assert_eq!(solver.check(), SatResult::Sat);
        let witness = solver
            .get_model()
            .unwrap()
            .eval(&input, true)
            .unwrap()
            .as_u64()
            .unwrap();
        assert_eq!(witness, changed_word);
        assert_eq!(replay(&original, witness), 0);
        assert_eq!(replay(&changed, witness), 1);
    }
}
