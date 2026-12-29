//! Check the actual ASCII specialization for every 64-bit input word.
//! This closed literal stays entirely in guest memory. The only valid
//! inputs are canonical u32 words, including indices beyond the end.
use super::*;
use wasmparser::{Operator, Parser, Payload};

fn example() -> Vec<u8> {
    compile(
        "n: u32",
        "bool",
        r#"let name = "AZ09_bCd"; name.is_char_boundary(n as usize)"#,
    )
}

fn disagreement(bytes: &[u8]) -> Bool {
    let module = Module::with_imports(bytes, &[]);
    let input = BV::new_const("boundary_word", 64);
    let valid = input.extract(31, 0).eq(u32v(4));
    let index = input.extract(63, 32);
    let expected = Outcome {
        trap: valid.not(),
        word: flag(index.bvule(u32v(8)), 64),
    };
    inequivalence(module.run("run", &[input]), expected)
}

#[test]
fn all_input_words_preserve_the_ascii_boundary_and_abi_check() {
    unsat("literal boundary", disagreement(&example()));
}

#[test]
fn excluding_the_last_boundary_has_a_counterexample() {
    let mut wasm = example();
    let mut edit = None;
    for payload in Parser::new(0).parse_all(&wasm) {
        let Payload::CodeSectionEntry(f) = payload.unwrap() else {
            continue;
        };
        for instruction in f.get_operators_reader().unwrap().into_iter_with_offsets() {
            let (op, at) = instruction.unwrap();
            match op {
                Operator::I32LeU => edit = Some((at, 0x49)),
                Operator::I64LeU => edit = Some((at, 0x54)),
                _ => {}
            }
        }
    }
    let (at, lt) = edit.expect("unsigned inclusive end check");
    wasm[at] = lt;
    assert_eq!(solver_for(disagreement(&wasm)).check(), SatResult::Sat);
}
