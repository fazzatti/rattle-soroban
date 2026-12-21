//! SDK source goes through the public compiler and the independent Wasm
//! replay API. Runtime checks with the actual SDK are under host/tests/sdk.
use rattle_soroban::{compile, compile_unverified, verifier::verify};

mod sdk_syntax {
    mod abi;
    mod calls;
    mod collections;
    mod declarations;
    mod examples;
    mod extensions;
    mod services;
    mod storage;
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
