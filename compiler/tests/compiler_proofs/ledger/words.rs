//! Check mixed storage directly over the emitted instruction stream.
//! Requests, accepted wire tags and traps are independent of the compiler's
//! symbolic storage implementation. Host replies need not echo the write.
use super::*;

fn guest(read: &str, write: &str) -> Vec<u8> {
    let load = if read == "Val" {
        // Exercise the fused presence test as well as a saved Option<u32>.
        "db.get::<_,Val>(&key).unwrap()".into()
    } else {
        format!("let got:Option<{read}>=db.get(&key); got.unwrap()")
    };
    build(
        &format!("key:u32,value:{write})->{read}"),
        "reads { persistent[key] } modifies { persistent[key] }",
        &format!(
            "let db=e.storage().persistent();
             db.set(&key, &value);
             {load}"
        ),
    )
}

fn disagreement(bytes: &[u8], read_raw: bool) -> Bool {
    let key = BV::new_const("wire_key", 64);
    let argument = BV::new_const("wire_argument", 64);
    let reply = BV::new_const("wire_reply", 64);
    let [put, has, get] = ["put", "has", "get"].map(failed);
    let present = Bool::new_const("wire_present");
    let uint = |v: &BV| v.extract(31, 0).eq(u32v(4));
    let start = if read_raw {
        Bool::and(&[uint(&key), uint(&argument)])
    } else {
        uint(&key)
    };
    let probe = Bool::and(&[start.clone(), put.not()]);
    let fetch = Bool::and(&[probe.clone(), has.not(), present.clone()]);
    let accepted = if read_raw {
        Bool::from_bool(true)
    } else {
        uint(&reply)
    };
    let success = Bool::and(&[fetch.clone(), get.not(), accepted]);
    let module = Module::with_imports(bytes, &[("l", "_", 3), ("l", "0", 2), ("l", "1", 2)]);
    let (actual, events) = module.scripted(
        "run",
        &[key.clone(), argument.clone()],
        &[
            ack(0, &put),
            Reply {
                import: 1,
                word: flag(present, 64),
                trap: has,
            },
            Reply {
                import: 2,
                word: reply.clone(),
                trap: get,
            },
        ],
    );
    let address = [key.clone(), word(1)];
    Bool::or(&[
        mismatch(&events[0], &start, &[key, argument, word(1)]),
        mismatch(&events[1], &probe, &address),
        mismatch(&events[2], &fetch, &address),
        inequivalence(
            actual,
            Outcome {
                word: reply,
                trap: success.not(),
            },
        ),
    ])
}

#[test]
fn raw_write_validates_the_whole_tag_only_on_the_typed_read() {
    unsat(
        "persistent Val write, u32 projection and failure order",
        disagreement(&guest("u32", "Val"), false),
    );
}

#[test]
fn typed_write_keeps_every_raw_answer_including_stored_void() {
    unsat(
        "persistent u32 write, independent Val projection and failure order",
        disagreement(&guest("Val", "u32"), true),
    );
}

#[test]
fn using_the_signed_tag_for_an_unsigned_read_has_a_counterexample() {
    let witness = solver_for(disagreement(&guest("i32", "Val"), false));
    assert_eq!(witness.check(), SatResult::Sat);
}
