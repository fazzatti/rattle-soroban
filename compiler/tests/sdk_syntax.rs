//! SDK source goes through the public compiler and the independent Wasm
//! replay API. Runtime checks with the actual SDK are under host/tests/sdk.
#[path = "support/sdk_input.rs"]
mod sdk_input;
use rattle_soroban::{compile, compile_unverified, verifier::verify};
use sdk_input::plain;

mod sdk_syntax {
    mod abi;
    mod batch_calls;
    mod borrowed_events;
    mod borrowed_lookups;
    mod byte_conversions;
    mod calls;
    mod client_bindings;
    mod client_extensions;
    mod client_results;
    mod collection_words;
    mod collections;
    mod conversion_boundaries;
    mod declarations;
    mod delegation;
    mod environment;
    mod event_boundaries;
    mod examples;
    mod extensions;
    mod folds;
    mod format;
    mod former_names;
    mod handle_conversions;
    mod inference;
    mod match_inference;
    mod membership;
    mod modules;
    mod prng_local;
    mod range_boundaries;
    mod range_bounds;
    mod scalar_xdr;
    mod services;
    mod signed;
    mod storage;
    mod storage_inference;
    mod string_from_bytes;
    mod symbol_conversions;
    mod traits;
    mod typed_reply;
    mod typed_tuple;
    mod unwrap;
    mod updates;
}

fn contract(body: &str) -> String {
    format!("#![no_std]\nuse soroban_sdk::*;\n#[contract] pub struct Test;\n{body}")
}

fn error(body: &str) -> String {
    compile_unverified(&contract(body))
        .err()
        .expect("invalid SDK source compiled")
}

fn model(body: &str) -> String {
    let source = contract(body);
    let compiled = compile(&source, true).unwrap();
    assert_eq!(compiled.wasm, compile_unverified(&source).unwrap().wasm);
    let proof = compiled.checks.unwrap();
    verify(&compiled.wasm, &proof.contracts, None).unwrap();
    proof.rattle_source
}

fn rejected(body: &str) -> String {
    let compiled = compile(&contract(body), true).unwrap();
    verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string()
}
