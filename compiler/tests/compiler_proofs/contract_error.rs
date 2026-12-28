//! Check the SDK's generated contract error conversions independently
//! of the source model. The two declaration codes have different high bits.
use super::*;
use ledger::mismatch;
use wasm::Reply;

fn kernel(argument: &str, result: &str, body: &str) -> Vec<u8> {
    artifact(&format!(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl,contracterror,Error,InvokeError}};
        #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
        pub enum Fault {{ Paused=3, High=4294967295 }}
        #[contract] pub struct Router;
        #[contractimpl] impl Router {{
            pub fn run(x:{argument}) -> {result} reads {{}} {{ {body} }}
        }}"#
    ))
}

fn is_declared(x: &BV) -> Bool {
    Bool::or(&[3, u32::MAX].map(|n| x.eq(u32v(n).concat(u32v(3)))))
}

#[test]
fn only_declared_words_enter_a_typed_contract_error() {
    let x = BV::new_const("typed_error", 64);
    for value in ["Error::from(x)", "Error::from(&x)", "x.into()"] {
        prove(
            value,
            &kernel("Fault", "Error", value),
            std::slice::from_ref(&x),
            Outcome {
                word: x.clone(),
                trap: is_declared(&x).not(),
            },
        );
    }
}

#[test]
fn noncontract_words_become_abort_but_any_contract_code_survives() {
    let x = BV::new_const("input_error", 64);
    let bytes = kernel(
        "Error",
        "Option<u32>",
        r#"
        match InvokeError::from(x) {
            InvokeError::Contract(code) => Some(code),
            InvokeError::Abort => None,
        }
    "#,
    );
    let tag = x.extract(7, 0).eq(BV::from_u64(3, 8));
    let code = x.extract(63, 32);
    let actual = Module::parse(&bytes).run("run", std::slice::from_ref(&x));
    let contract = x.extract(31, 0).eq(u32v(3));
    let expected = Outcome {
        word: contract.ite(&code.concat(u32v(4)), &word(2)),
        trap: tag.not(),
    };
    unsat("InvokeError conversion", inequivalence(actual, expected));
    // A decoder checking the category bits alone admits a malformed tag.
    let actual = Module::parse(&bytes).run("run", std::slice::from_ref(&x));
    let bad = Outcome {
        word: code.concat(u32v(4)),
        trap: x.extract(31, 8).ne(BV::from_u64(0, 24)),
    };
    let witness = Bool::and(&[
        tag.not(),
        x.extract(63, 63).eq(BV::from_u64(1, 1)),
        inequivalence(actual, bad),
    ]);
    assert_eq!(solver_for(witness).check(), SatResult::Sat);
}

#[test]
fn failed_and_successful_conversions_store_the_exact_category_and_code() {
    // The local result is a pair. Check all input words, the exact words
    // sent to the vector constructor and the read used to select its flag.
    let x = BV::new_const("input_error", 64);
    let valid = x.extract(7, 0).eq(BV::from_u64(3, 8));
    let known = is_declared(&x);
    for body in ["Fault::try_from(x).is_ok()", "Fault::try_from(&x).is_ok()"] {
        let bytes = kernel("Error", "bool", body);
        let module = Module::with_imports(&bytes, &[("v", "1", 2), ("v", "g", 2)]);
        let answer = flag(known.clone(), 64);
        let traps: Vec<_> = (0..3)
            .map(|i| Bool::new_const(format!("trap_{i}")))
            .collect();
        let handle = |i: usize| BV::new_const(format!("pair_{i}"), 32).concat(u32v(75));
        let requests = [
            Reply {
                import: 1,
                word: handle(0),
                trap: traps[0].clone(),
            },
            Reply {
                import: 1,
                word: handle(1),
                trap: traps[1].clone(),
            },
            Reply {
                import: 0,
                word: answer.clone(),
                trap: traps[2].clone(),
            },
        ];
        let (value, trace) = module.scripted("run", std::slice::from_ref(&x), &requests);
        let mut wrong = vec![];
        for (i, condition) in [known.clone(), known.not()].into_iter().enumerate() {
            let enabled = Bool::and(&[valid.clone(), condition]);
            let event = &trace[i];
            wrong.push(mismatch(
                event,
                &enabled,
                &[word(4), u32v(2).concat(u32v(4))],
            ));
            wrong.push(Bool::and(&[enabled.clone(), event.word_at(0).ne(&answer)]));
            wrong.push(Bool::and(&[enabled, event.word_at(8).ne(&x)]));
        }
        let read = Bool::and(&[valid.clone(), known.ite(&traps[0], &traps[1]).not()]);
        wrong.push(mismatch(
            &trace[2],
            &read,
            &[known.ite(&handle(0), &handle(1)), word(4)],
        ));
        wrong.push(inequivalence(
            value,
            Outcome {
                word: answer,
                trap: Bool::or(&[read.not(), traps[2].clone()]),
            },
        ));
        unsat(body, Bool::or(&wrong));
    }
}
