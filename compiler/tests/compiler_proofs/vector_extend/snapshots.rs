//! Constructor allocation order is observable through the guest Val
//! payload. Inspect both the data copied into guest memory and the exact
//! sequence of requests, including a failure at every possible boundary.
use super::*;

#[derive(Clone, Copy, Debug)]
enum Source {
    Words,
    Bytes,
    Forwarded,
    Borrowed,
    Interior,
    Checked,
}

fn disagreement(source: Source, swapped: bool) -> Bool {
    let (helper, output, init, copy, imports) = match source {
        Source::Words => (
            "",
            "Vec<u32>",
            "[a,b]",
            "Vec::from_array(&e,row)",
            vec![("v", "g", 2)],
        ),
        Source::Bytes => (
            "",
            "Bytes",
            "[a as u8,b as u8]",
            "Bytes::from_array(&e,&row)",
            vec![("b", "3", 2)],
        ),
        Source::Forwarded => (
            "fn copy(e:&Env, row:&[u8])->Bytes { Bytes::from_slice(e,row) }",
            "Bytes",
            "[a as u8,b as u8]",
            // Both calls use a snapshot. The remaining private helper
            // has no caller observing its handles and needs no host imports.
            "copy(&e,&row)",
            vec![("b", "3", 2)],
        ),
        Source::Borrowed => (
            "fn copy(e:&Env, row:&[u8], _n:u32)->Bytes { Bytes::from_slice(e,row) }",
            "Bytes",
            "[a as u8,b as u8]",
            "copy(&e,&row,b)",
            vec![("b", "3", 2)],
        ),
        Source::Interior => (
            "fn copy(e:&Env,_x:u32,row:&[u8],_y:u32)->Bytes { Bytes::from_slice(e,row) }",
            "Bytes",
            "[a as u8,b as u8]",
            "copy(&e,a,&row,b)",
            vec![("b", "3", 2)],
        ),
        Source::Checked => (
            "fn copy(e:&Env, row:&[u8], n:u32)->Bytes { assert!(n != 0); Bytes::from_slice(e,row) }",
            "Bytes",
            "[a as u8,b as u8]",
            "copy(&e,&row,b)",
            // In this case the live helper imports len and slice before
            // the public method imports the original array constructor.
            vec![("b", "8", 1), ("b", "f", 3), ("b", "3", 2)],
        ),
    };
    let tail = if swapped {
        "if which {second} else {first}"
    } else {
        "if which {first} else {second}"
    };
    let bytes = artifact(&format!(
        r#"#![no_std]
        {helper}
        #[contract] pub struct Kernel;
        #[contractimpl] impl Kernel {{
            pub fn run(e:Env,a:u32,b:u32,which:bool)->{output} reads {{}} {{
                let row={init};
                let first={copy};
                let second={copy};
                assert!(!first.to_val().shallow_eq(&second.to_val()));
                {tail}
            }}
        }}
    "#
    ));
    let module = Module::with_imports(&bytes, &imports);
    let [a, b, which] = ["first scalar", "second scalar", "choose"].map(|s| BV::new_const(s, 64));
    let valid = Bool::and(&[
        tagged(&a),
        tagged(&b),
        Bool::or(&[which.eq(word(1)), which.eq(word(0))]),
    ]);
    let tag = if matches!(source, Source::Words) {
        75
    } else {
        72
    };
    let [input, left, right] =
        ["private", "left", "right"].map(|s| BV::new_const(s, 32).concat(u32v(tag)));
    let mut replies = vec![];
    let mut requests = vec![];
    let mut add = |index, reply: BV, args: Vec<BV>, input: bool| {
        replies.push(Reply {
            import: index,
            word: reply,
            trap: Bool::new_const(format!("request {} failed", requests.len())),
        });
        requests.push((args, input));
    };
    let create = vec![pack(0), pack(2)];
    if matches!(source, Source::Checked) {
        add(2, input.clone(), create.clone(), true);
        for value in [&left, &right] {
            add(0, pack(2), vec![input.clone()], false);
            add(
                1,
                value.clone(),
                vec![input.clone(), pack(0), pack(2)],
                false,
            );
        }
    } else {
        add(0, left.clone(), create.clone(), true);
        add(0, right.clone(), create, true);
    }
    let (actual, events) = module.scripted("run", &[a.clone(), b.clone(), which.clone()], &replies);
    let mut live = valid;
    let mut violations = vec![];
    for (i, ((event, (args, buffer)), reply)) in
        events.iter().zip(requests).zip(&replies).enumerate()
    {
        // The checked helper has a real precondition inside the guest.
        // The original array has already been built when its guard runs.
        if i == 1 && matches!(source, Source::Checked) {
            live = Bool::and(&[live, b.ne(pack(0))]);
        }
        violations.push(differs(event, &live, &args));
        if buffer {
            let wrong = if matches!(source, Source::Words) {
                Bool::or(&[event.word_at(0).ne(&a), event.word_at(8).ne(&b)])
            } else {
                event
                    .word_at(0)
                    .extract(15, 0)
                    .ne(b.extract(39, 32).concat(a.extract(39, 32)))
            };
            violations.push(Bool::and(&[live.clone(), wrong]));
        }
        live = Bool::and(&[live, reply.trap.not()]);
    }
    violations.push(inequivalence(
        actual,
        Outcome {
            word: which.eq(word(1)).ite(&left, &right),
            trap: Bool::or(&[live.not(), left.eq(&right)]),
        },
    ));
    Bool::or(&violations)
}

#[test]
fn named_array_constructors_and_borrowed_copies_have_exact_host_scripts() {
    for source in [
        Source::Words,
        Source::Bytes,
        Source::Forwarded,
        Source::Borrowed,
        Source::Interior,
        Source::Checked,
    ] {
        unsat(
            &format!("allocation and payload {source:?}"),
            disagreement(source, false),
        );
        assert_eq!(
            solver_for(disagreement(source, true)).check(),
            SatResult::Sat,
            "{source:?}"
        );
    }
}
