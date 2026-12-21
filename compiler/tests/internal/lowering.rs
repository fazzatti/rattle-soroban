//! Exercise both emitter guardrails without weakening the source language.
use super::*;

fn program() -> Program {
    crate::soroban::build("#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn value()->u32{1}")
        .unwrap()
}

#[test]
fn a_proof_only_instruction_cannot_escape_into_the_runtime() {
    let mut p = program();
    p.methods[0].code = vec![Step::Result];
    assert!(emit(&p)
        .unwrap_err()
        .contains("cannot execute a specification"));
}

#[test]
fn malformed_local_indices_are_caught_before_bytes_are_returned() {
    let mut p = program();
    p.methods[0].code = vec![Step::Get(100)];
    assert!(emit(&p).unwrap_err().contains("invalid generated Wasm"));
}
