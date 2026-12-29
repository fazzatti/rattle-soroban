//! Check the actual SDK search call and both result lanes independently of
//! the backend IR. The host chooses any index, success bit and failure flag.
use super::*;
use wasmparser::{Operator, Parser, Payload};

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::Vec;
#[contract] pub fn run(v: Vec<u32>, needle: u32) -> u32 reads {} {
    match v.binary_search(needle) {
        Ok(i) => i,
        Err(i) => i.wrapping_add(1),
    }
}"#;

fn difference(bytes: &[u8]) -> Bool {
    let module = Module::with_imports(bytes, &[("v", "f", 2)]);
    let v = BV::new_const("search_vec", 64);
    let needle = BV::new_const("search_key", 64);
    let valid = Bool::and(&[
        v.extract(31, 0).eq(u32v(75)),
        needle.extract(31, 0).eq(u32v(4)),
    ]);
    let args = [v, needle];
    let index = BV::new_const("search_index", 32);
    let found = Bool::new_const("search_found");
    let failure = Bool::new_const("search_trap");
    let reply = wasm::Reply {
        import: 0,
        word: flag(found.clone(), 32).concat(&index),
        trap: failure.clone(),
    };
    let (out, trace) = module.scripted("run", &args, &[reply]);
    assert_eq!(trace.len(), 1);
    let expected = Outcome {
        word: found.ite(&index, &index.bvadd(u32v(1))).concat(u32v(4)),
        trap: Bool::or(&[valid.not(), failure]),
    };
    Bool::or(&[
        ledger::mismatch(&trace[0], &valid, &args),
        inequivalence(out, expected),
    ])
}

#[test]
fn the_compiled_vector_search_preserves_tag_checks_results_and_host_traps() {
    let bytes = artifact(SOURCE);
    unsat("SDK vector search", difference(&bytes));
}

#[test]
fn moving_the_index_one_bit_changes_the_result() {
    let mut bytes = artifact(SOURCE);
    let mut shift = None;
    for payload in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(f) = payload.unwrap() else {
            continue;
        };
        let mut host = false;
        let mut prior = None;
        for op in f.get_operators_reader().unwrap().into_iter_with_offsets() {
            let (op, at) = op.unwrap();
            host |= matches!(op, Operator::Call { function_index: 0 });
            if host && matches!(op, Operator::I64Shl) && prior.is_some() {
                shift = prior;
                break;
            }
            prior = matches!(op, Operator::I64Const { value: 32 }).then_some(at + 1);
        }
        if shift.is_some() {
            break;
        }
    }
    let at = shift.expect("index placed in high 32 bits");
    assert_eq!(bytes[at], 32);
    bytes[at] = 31;
    assert_eq!(solver_for(difference(&bytes)).check(), SatResult::Sat);
}
