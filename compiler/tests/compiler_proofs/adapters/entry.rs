//! Check the physical public entry prefix over arbitrary raw words.
//! A trap in either original validation forbids a returned result.
use super::*;
use std::{collections::BTreeSet, fmt::Write};

fn kernel() -> Vec<u8> {
    let mut source=String::from("#![dialect(Rust)]\n#![soroban]\n#[contract] pub struct Inputs;\n#[contractimpl] impl Inputs {\n");
    for (left, x) in [(4, "u32"), (5, "i32")] {
        for (right, y) in [(4, "u32"), (5, "i32")] {
            // Distinct bodies and order-sensitive uses of both arguments.
            for n in 1..=12 {
                writeln!(
                    source,
                    "pub fn pair{left}{right}_{n}(x:{x},y:{y})->u32 reads {{}} {{
                    (x as u32).wrapping_sub(y as u32).wrapping_add({n}u32)
                }}"
                )
                .unwrap();
            }
        }
    }
    source.push('}');
    artifact(&source)
}

fn target(m: &Module<'_>, name: &str, forward_first: bool) -> usize {
    let ops = body(m, m.exports[name]);
    let [(Op::LocalGet { local_index: a }, _), (Op::LocalGet { local_index: b }, _), (Op::Call { function_index }, _), tail @ ..] =
        ops.as_slice()
    else {
        panic!("missing paired checks in {name}")
    };
    if forward_first {
        assert_eq!((*a, *b), (1, 0), "{name} must put the first word on top");
        assert!(!matches!(
            tail,
            [(Op::LocalSet { .. } | Op::LocalTee { .. }, _), ..]
        ));
    } else {
        assert_eq!((*a, *b), (0, 1), "{name} must keep distinct tags ordered");
        assert!(matches!(tail, [(Op::LocalSet { local_index: 1 }, _), ..]));
    }
    let index = *function_index as usize;
    assert!(!m.exports.values().any(|&f| f == index));
    index
}

fn valid(args: &[BV; 2], a: u32, b: u32) -> Bool {
    Bool::and(&[
        args[0].extract(31, 0).eq(u32v(a)),
        args[1].extract(31, 0).eq(u32v(b)),
    ])
}

fn wrong(m: &Module<'_>, args: &[BV; 2], a: u32, b: u32, n: u32) -> Bool {
    let [x, y] = args.each_ref().map(|v| v.extract(63, 32));
    inequivalence(
        m.run(&format!("pair{a}{b}_{n}"), args),
        Outcome {
            word: x.bvsub(y).bvadd(u32v(n)).concat(u32v(4)),
            trap: valid(args, a, b).not(),
        },
    )
}

#[test]
fn all_four_tag_orders_reject_noncanonical_words_and_preserve_both_payloads() {
    let bytes = kernel();
    let module = Module::parse(&bytes);
    let args = ["left", "right"].map(|id| BV::new_const(id, 64));
    let mut targets = BTreeSet::new();
    for a in [4, 5] {
        for b in [4, 5] {
            let first = target(&module, &format!("pair{a}{b}_1"), a == b);
            assert!(targets.insert(first));
            for n in 1..=12 {
                let name = format!("pair{a}{b}_{n}");
                assert_eq!(target(&module, &name, a == b), first);
                unsat(&name, wrong(&module, &args, a, b, n));
            }
        }
    }
}

fn execute(bytes: &[u8], input: [u64; 2]) -> Result<i64, wasmi::Error> {
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let entry = instance
        .get_typed_func::<(i64, i64), i64>(&store, "pair44_1")
        .unwrap();
    entry.call(&mut store, (input[0] as i64, input[1] as i64))
}

#[test]
fn a_cancelling_error_and_returning_the_other_word_both_have_replayable_witnesses() {
    let bytes = kernel();
    let m = Module::parse(&bytes);
    let ops = body(&m, target(&m, "pair44_1", true));
    let args = ["first", "second"].map(|id| BV::new_const(id, 64));

    // XOR in place of OR cancels the same reserved-bit error in each
    // input. Both words retain the expected low tag byte.
    let at = unique(
        ops.iter()
            .filter_map(|(op, i)| matches!(op, Op::I64Or).then_some(*i)),
    );
    let mut cancel = bytes.clone();
    assert_eq!(cancel[at], 0x84);
    cancel[at] = 0x85;
    let malformed = valid(&args, 0x80000004, 0x80000004);
    let fail = witness(
        wrong(&Module::parse(&cancel), &args, 4, 4, 1),
        malformed,
        &args,
    );
    assert!(execute(&bytes, fail).is_err());
    assert!(execute(&cancel, fail).is_ok());

    // The call consumes y, x and must leave x. Returning the first
    // operand instead evaluates y - y, even with both checks intact.
    let [.., (Op::LocalGet { local_index: 1 }, i), (Op::End, _)] = ops.as_slice() else {
        panic!()
    };
    let other = retarget(&bytes, *i, 0x20, 1, 0);
    let sample = witness(
        wrong(&Module::parse(&other), &args, 4, 4, 1),
        valid(&args, 4, 4),
        &args,
    );
    assert_ne!(sample[0], sample[1]);
    assert_ne!(
        execute(&bytes, sample).unwrap(),
        execute(&other, sample).unwrap()
    );
    assert_eq!(execute(&other, sample).unwrap(), (1_i64 << 32) | 4);
}

#[test]
fn repeating_the_forwarded_word_in_the_caller_hides_a_malformed_second_argument() {
    let bytes = kernel();
    let m = Module::parse(&bytes);
    let ops = body(&m, m.exports["pair44_1"]);
    let [(Op::LocalGet { local_index: 1 }, at), (Op::LocalGet { local_index: 0 }, _), ..] =
        ops.as_slice()
    else {
        panic!()
    };
    let duplicate = retarget(&bytes, *at, 0x20, 1, 0);
    let args = ["checked", "skipped"].map(|id| BV::new_const(id, 64));
    let sample = witness(
        wrong(&Module::parse(&duplicate), &args, 4, 4, 1),
        valid(&args, 4, 0x80000004),
        &args,
    );
    assert!(execute(&bytes, sample).is_err());
    assert!(execute(&duplicate, sample).is_ok());
}
