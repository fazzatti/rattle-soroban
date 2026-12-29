//! Check the published guest without consulting Rust source or running it.
use rattle_soroban::{compile_unverified, inspect_sdk_wasm};
use stellar_xdr::{Limits, ScSpecEntry, WriteXdr};
use wasm_encoder::{
    CodeSection, CustomSection, EntityType, ExportKind, ExportSection, Function, FunctionSection,
    ImportSection, Instruction, MemoryType, Module, StartSection, TypeSection, ValType,
};

fn function(param: &str) -> ScSpecEntry {
    let source = format!(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn run({param}:u32)->u32 {{ {param} }}"
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    inspect_sdk_wasm(&wasm)
        .unwrap()
        .specification
        .into_iter()
        .next()
        .unwrap()
}

fn metadata(m: &mut Module, bytes: &[u8]) {
    m.section(&CustomSection {
        name: "contractenvmetav0".into(),
        data: bytes.into(),
    });
}
fn spec(m: &mut Module, bytes: &[u8]) {
    m.section(&CustomSection {
        name: "contractspecv0".into(),
        data: bytes.into(),
    });
}
fn identity(n: usize, input: ValType) -> Module {
    let mut module = Module::new();
    let mut types = TypeSection::new();
    types.ty().function(vec![input; n], [ValType::I64]);
    module.section(&types);
    module.section(FunctionSection::new().function(0));
    module.section(ExportSection::new().export("run", ExportKind::Func, 0));
    let mut f = Function::new([]);
    f.instruction(&Instruction::I64Const(4))
        .instruction(&Instruction::End);
    module.section(CodeSection::new().function(&f));
    module
}
fn guest() -> Module {
    let mut m = identity(1, ValType::I64);
    metadata(&mut m, &soroban_env_common::meta::XDR);
    m
}
fn rejected(m: Module, expected: &str) {
    let msg = inspect_sdk_wasm(&m.finish()).unwrap_err();
    assert!(msg.contains(expected), "{expected} {msg}");
}

#[test]
fn exact_declarations_are_order_independent_but_conflicts_are_rejected() {
    let mut m = guest();
    let body = function("a").to_xdr(Limits::none()).unwrap();
    spec(&mut m, &body);
    spec(&mut m, &body);
    let info = inspect_sdk_wasm(m.as_slice()).unwrap();
    assert_eq!(info.specification.len(), 1);
    assert_eq!(info.functions["run"], 1);
    assert!(info.imports.is_empty());
    spec(&mut m, &function("b").to_xdr(Limits::none()).unwrap());
    rejected(m, "conflicting declarations");
}

#[test]
fn missing_malformed_and_future_protocol_sections_cannot_pass() {
    rejected(Module::new(), "missing contractenvmetav0");
    rejected(guest(), "no SDK function");
    let mut m = guest();
    metadata(&mut m, &soroban_env_common::meta::XDR);
    rejected(m, "one protocol 30");
    let mut m = identity(1, ValType::I64);
    metadata(&mut m, &[0, 0, 0, 0, 0, 0, 0, 31, 0, 0, 0, 0]);
    rejected(m, "protocol 30");
    let mut m = guest();
    spec(&mut m, &[0u8; 3]);
    rejected(m, "invalid contractspecv0");
    let mut m = guest();
    let mut f = function("a");
    let ScSpecEntry::FunctionV0(ref mut entry) = f else {
        panic!()
    };
    entry.name.0 = vec![0xff].try_into().unwrap();
    spec(&mut m, &f.to_xdr(Limits::none()).unwrap());
    rejected(m, "non-UTF-8");
}

#[test]
fn wasm_signatures_and_xdr_argument_count_must_agree() {
    let mut m = identity(2, ValType::I64);
    metadata(&mut m, &soroban_env_common::meta::XDR);
    spec(&mut m, &function("a").to_xdr(Limits::none()).unwrap());
    rejected(m, "disagree");
    rejected(identity(1, ValType::I32), "i64 arguments");
    rejected(identity(33, ValType::I64), "at most 32");
    rejected(identity(1, ValType::F64), "invalid Soroban Wasm");
    let mut m = Module::new();
    let mut types = TypeSection::new();
    types.ty().function([], []);
    m.section(&types);
    m.section(FunctionSection::new().function(0));
    m.section(&StartSection { function_index: 0 });
    let mut f = Function::new([]);
    f.instruction(&Instruction::End);
    m.section(CodeSection::new().function(&f));
    rejected(m, "start function");
}

#[test]
fn only_production_functions_with_exact_arity_can_be_imported() {
    let mut m = Module::new();
    let mem = MemoryType {
        minimum: 1,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    };
    m.section(ImportSection::new().import("env", "memory", mem));
    rejected(m, "only Soroban host");
    for (module, name, err) in [
        ("v", "1", "wrong argument count"),
        ("t", "_", "unknown host import"),
        ("env", "arbitrary", "unknown host import"),
    ] {
        let mut m = Module::new();
        let mut types = TypeSection::new();
        types.ty().function([], [ValType::I64]);
        m.section(&types);
        m.section(ImportSection::new().import(module, name, EntityType::Function(0)));
        rejected(m, err);
    }
    let all = include_str!("fixtures/builtins.rt");
    let info = inspect_sdk_wasm(&compile_unverified(all).unwrap().wasm).unwrap();
    assert!(!info.imports.is_empty());
    assert!(info.specification.len() > info.functions.len());
}
