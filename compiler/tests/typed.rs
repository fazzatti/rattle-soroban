//! Language diagnostics, ABI boundaries and regressions in proof semantics.
//! Use the same public entry points as the build and replay commands.
use rattle_soroban::{compile, compile_unverified, verifier::verify};

mod typed {
    mod collections;
    mod conditions;
    mod declarations;
    mod expressions;
    mod iteration;
    mod lifetimes;
    mod numbers;
    mod primitive;
    mod specifications;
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
