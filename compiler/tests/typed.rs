//! Language diagnostics, ABI boundaries and regressions in proof semantics.
//! Use the same public entry points as the build and replay commands.
#[path = "support/sdk_input.rs"]
mod sdk_input;
use rattle_soroban::{compile, compile_unverified, verifier::verify};
use sdk_input::plain;

mod typed {
    mod arrays;
    mod borrows;
    mod callbacks;
    mod collections;
    mod conditions;
    mod control;
    mod conversions;
    mod counts;
    mod coverage_paths;
    mod declarations;
    mod dispatch;
    mod encoding;
    mod expressions;
    mod generics;
    mod heap;
    mod heap_edits;
    mod helpers;
    mod iteration;
    mod iterators;
    mod lazy;
    mod lifetimes;
    mod macros;
    mod narrow;
    mod nonzero;
    mod numbers;
    mod outcomes;
    mod owned_text;
    mod parse_text;
    mod partitions;
    mod patterns;
    mod presence;
    mod primitive;
    mod proof_library;
    mod receivers;
    mod schemas;
    mod scratch;
    mod sentinels;
    mod short_symbols;
    mod slice_parts;
    mod slices;
    mod solidity;
    mod specifications;
    mod tails;
    mod text_patterns;
    mod unicode;
    mod unicode_text;
    mod val;
    mod wrappers;
    mod xdr;
}

fn contract(body: &str) -> String {
    format!("#![dialect(Rust)]\n#![soroban]\n{body}")
}

fn diagnostic(body: &str) -> String {
    compile_unverified(&contract(body))
        .err()
        .expect("invalid source accepted")
}

fn proof_error(body: &str) -> String {
    let module = compile(&contract(body), true).unwrap();
    verify(&module.wasm, &module.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string()
}

fn model(body: &str) -> String {
    let module = compile(&contract(body), true).unwrap();
    let proof = module.checks.unwrap();
    verify(&module.wasm, &proof.contracts, None).unwrap();
    proof.rattle_source
}
