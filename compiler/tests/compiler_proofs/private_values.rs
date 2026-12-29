//! Check the actual closed-value kernels without assuming typed inputs.
//! No Soroban host reply is a premise: a constructor or projection import
//! here would itself violate the shape of the intended optimization.
use super::*;
use wasmparser::{Operator, Parser, Payload};

const CHAIN: &str = include_str!("../parity/chains/contract.rt");
const PAIR: &str = r#"#![dialect(Rust)]
#![soroban]
struct Reading { amount:u32, live:bool }
fn choose(row:Reading, fallback:u32) -> u32 {
    if row.live { row.amount } else { fallback }
}
#[contract] pub fn run(first:u32, second:u32, choose_second:bool)->u32
reads {}
ensures {result==if choose_second {second} else {first}}
{
    choose(Reading { live:choose_second, amount:second },first)
}"#;

fn differs(bytes: &[u8], name: &str) -> Bool {
    difference(&Module::parse(bytes), name)
}

fn difference(module: &Module<'_>, name: &str) -> Bool {
    let [first, second, flag] = ["first", "second", "choose_second"].map(|s| BV::new_const(s, 64));
    let trap = Bool::or(&[
        first.extract(31, 0).ne(u32v(4)),
        second.extract(31, 0).ne(u32v(4)),
        flag.bvugt(word(1)),
    ]);
    let expected = Outcome {
        trap,
        word: flag.eq(word(1)).ite(&second, &first),
    };
    inequivalence(module.run(name, &[first, second, flag]), expected)
}

#[test]
fn private_register_slots_preserve_both_boxed_paths_without_memory_or_imports() {
    let bytes = memory_artifact(CHAIN);
    let module = Module::registers(&bytes, &[], 15);
    for name in ["follow", "revise"] {
        unsat(name, difference(&module, name));
    }
}

#[test]
fn boxed_tail_selection_and_replacement_preserve_all_argument_words() {
    let bytes = artifact(CHAIN);
    for method in ["follow", "revise"] {
        unsat(method, differs(&bytes, method));
    }
}

#[test]
fn a_packed_record_keeps_the_declared_field_order_and_the_public_entry_checks() {
    let bytes = artifact(PAIR);
    unsat("private two-field record", differs(&bytes, "run"));
    // Sorting these field names places the Bool in the low lane instead.
    let other = artifact(&PAIR.replace("amount", "value"));
    assert_ne!(bytes, other);
    unsat(
        "private record with the lanes reversed",
        differs(&other, "run"),
    );
}

#[test]
fn a_changed_lane_shift_has_a_distinguishing_input() {
    let mut bytes = artifact(PAIR);
    let mut site = None;
    for payload in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(f) = payload.unwrap() {
            let mut prev = None;
            for op in f.get_operators_reader().unwrap().into_iter_with_offsets() {
                let (op, at) = op.unwrap();
                if matches!(op, Operator::I64ShrU | Operator::I64Shl) && prev.is_some() {
                    site = prev;
                    break;
                }
                prev = matches!(op, Operator::I64Const { value: 32 }).then_some(at + 1);
            }
        }
        if site.is_some() {
            break;
        }
    }
    let i = site.expect("the record uses 32-bit lanes");
    assert_eq!(bytes[i], 32);
    bytes[i] = 31;
    assert_eq!(solver_for(differs(&bytes, "run")).check(), SatResult::Sat);
}
