//! The decoder enforces stack typing first. Test the execution engine
//! independently so a future decoder extension cannot authorize an opcode
//! for which the interpreter has no semantics.
use super::{
    wasm::{Function, Module},
    Storage,
};
use std::collections::BTreeMap;
use wasmparser::Operator;

fn module(ops: Vec<Operator<'static>>) -> Module<'static> {
    Module {
        imports: vec![],
        exports: BTreeMap::from([("call".to_owned(), 0)]),
        functions: vec![Function {
            arity: 0,
            locals: vec![],
            ops,
            jump: BTreeMap::new(),
        }],
    }
}

#[test]
fn a_missing_operand_stops_symbolic_execution() {
    let wasm = module(vec![Operator::Drop, Operator::End]);
    let err = wasm.paths("call", &[], &Storage::new()).err().unwrap();
    assert_eq!(err.to_string(), "missing Wasm operand");
}

#[test]
fn the_machine_cannot_treat_an_unknown_operator_as_a_known_one() {
    let wasm = module(vec![
        Operator::I64Const { value: 1 },
        Operator::I64Const { value: 2 },
        Operator::I64Mul,
        Operator::End,
    ]);
    let err = wasm.paths("call", &[], &Storage::new()).err().unwrap();
    assert!(err.to_string().contains("unmodeled instruction"));
}

#[test]
fn a_terminal_state_cannot_discard_an_extra_operand() {
    let wasm = module(vec![
        Operator::I64Const { value: 1 },
        Operator::I64Const { value: 2 },
        Operator::End,
    ]);
    let err = wasm.paths("call", &[], &Storage::new()).err().unwrap();
    assert_eq!(err.to_string(), "expected one i64 result");
}
