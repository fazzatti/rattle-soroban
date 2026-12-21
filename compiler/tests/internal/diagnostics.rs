//! A diagnostic must remain useful when execution produced no witness.
use super::*;

#[test]
fn a_malformed_short_symbol_is_shown_as_a_word() {
    let topic = (64 << 8) | 14;
    assert_eq!(symbol_name(topic), "0x400e");
}

#[test]
fn an_incomplete_interpreter_trace_does_not_invent_a_failed_clause() {
    let text = "#![dialect(Rust)]\n#[contract] pub fn zero()->u32 ensures { result==0 } { 0 }";
    let m = crate::compile(text, true).unwrap();
    let contracts = m.checks.unwrap().contracts;
    let scope = Inputs::new(&contracts[0]);
    let domain = scope.domain().unwrap();
    let module = crate::verifier::decode(&m.wasm, &[("zero", &[])]).unwrap();
    let paths = module.paths("zero", &[], &Storage::new()).unwrap();
    let solver = solver_for(&Bool::from_bool(true)).unwrap();
    assert!(satisfiable(&solver, "zero").unwrap());
    let model = solver.get_model().unwrap();
    let msg = scope.witness(&model, &paths, &domain, false);
    assert!(msg.contains("No failing clause was found"));
    assert!(!msg.contains("Expected result"));
}
