//! Exercise the legacy numeric verifier through the public decoder. Each
//! replacement body is a valid Wasm program independent of the compiler IR.
use rattle_soroban::{
    compile_unverified,
    verifier::{decode, pack, verify, Contract, Slot, Storage},
};
use wasm_encoder::{
    CodeSection, CustomSection, ExportKind, ExportSection, Function, FunctionSection,
    ImportSection, Instruction as I, Module, TypeSection,
    ValType::{self, I32, I64},
};
use wasmparser::{Parser, Payload};
use z3::ast::{Ast, Bool, BV};

const INTERFACE: &[(&str, &[String])] = &[("run", &[])];

fn abi(m: &mut Module, name: &str) {
    let s = format!("#![dialect(Rust)]\n#[contract] pub fn {name}()->u32 {{0}}");
    let input = compile_unverified(&s).unwrap();
    for p in Parser::new(0).parse_all(&input.wasm) {
        if let Payload::CustomSection(s) = p.unwrap() {
            m.section(&CustomSection {
                name: s.name().into(),
                data: s.data().into(),
            });
        }
    }
}

fn body(locals: &[ValType], instructions: &[I]) -> Function {
    let mut f = Function::new_with_locals_types(locals.iter().copied());
    for i in instructions {
        f.instruction(i);
    }
    f.instruction(&I::End);
    f
}

fn functions(name: &str, arity: usize, bodies: &[Function], event: bool) -> Vec<u8> {
    let mut m = Module::new();
    let mut types = TypeSection::new();
    types.ty().function(vec![I64; arity], [I64]);
    types.ty().function([I64, I64], [I64]);
    m.section(&types);
    if event {
        m.section(ImportSection::new().import("x", "1", wasm_encoder::EntityType::Function(1)));
    }
    let mut functions = FunctionSection::new();
    let mut code = CodeSection::new();
    for f in bodies {
        functions.function(0);
        code.function(f);
    }
    m.section(&functions);
    m.section(ExportSection::new().export(name, ExportKind::Func, u32::from(event)));
    m.section(&code);
    abi(&mut m, "run");
    m.finish()
}

fn error(wasm: &[u8]) -> String {
    decode(wasm, INTERFACE)
        .err()
        .expect("invalid module was accepted")
        .to_string()
}

#[test]
fn a_packed_u32_is_a_canonical_soroban_word() {
    let x = pack(&BV::from_u64(0xfedcba98, 32));
    assert_eq!(x.simplify().as_u64(), Some(0xfedcba9800000004));
}

#[test]
fn unsigned_comparisons_and_zero_checks_keep_wasm_widths() {
    let b = body(
        &[I32],
        &[
            I::I64Const(-1),
            I::I64Const(0),
            I::I64LtU,
            I::I32Eqz,
            I::LocalSet(0),
            I::I64Const(1),
            I::I64Const(1),
            I::I64LeU,
            I::LocalGet(0),
            I::I32Eq,
            I::I64Const(-1),
            I::I64Const(1),
            I::I64GeU,
            I::I32Eq,
            I::I64Const(0),
            I::I64Eqz,
            I::I32Eq,
            I::If(wasm_encoder::BlockType::Result(I64)),
            I::I64Const(17),
            I::Else,
            I::I64Const(42),
            I::End,
        ],
    );
    let bytes = functions("run", 0, &[b], false);
    let module = decode(&bytes, INTERFACE).unwrap();
    let paths = module.paths("run", &[], &Storage::new()).unwrap();
    assert_eq!(paths.len(), 2);
    let yes = paths
        .iter()
        .find(|p| p.path.simplify().as_bool() == Some(true))
        .unwrap();
    assert_eq!(yes.result.as_ref().unwrap().as_u64(), Some(17));
}

#[test]
fn a_terminal_leaf_starts_with_fresh_zero_locals() {
    let entry = body(&[I64], &[I::I64Const(99), I::LocalSet(0), I::Call(1)]);
    let leaf = body(&[I64], &[I::LocalGet(0)]);
    let bytes = functions("run", 0, &[entry, leaf], false);
    let paths = decode(&bytes, INTERFACE)
        .unwrap()
        .paths("run", &[], &Storage::new())
        .unwrap();
    assert_eq!(paths[0].result.as_ref().unwrap().as_u64(), Some(0));
}

#[test]
fn replay_rejects_untyped_arguments() {
    let bytes = functions("run", 0, &[body(&[], &[I::I64Const(4)])], false);
    let err = decode(&bytes, INTERFACE)
        .unwrap()
        .paths("run", &[BV::from_u64(1, 32)], &Storage::new())
        .err()
        .unwrap();
    assert!(err.to_string().contains("invalid argument widths"));
}

#[test]
fn replay_rejects_untyped_storage() {
    let bytes = functions("run", 0, &[body(&[], &[I::I64Const(4)])], false);
    let slots = Storage::from([(
        1,
        Slot {
            present: Bool::from_bool(true),
            raw: BV::from_u64(1, 32),
        },
    )]);
    let err = decode(&bytes, INTERFACE)
        .unwrap()
        .paths("run", &[], &slots)
        .err()
        .unwrap();
    assert!(err.to_string().contains("invalid storage width"));
}

#[test]
fn events_must_use_a_vector_returned_by_the_host() {
    let b = body(&[], &[I::I64Const(75), I::I64Const(4), I::Call(0)]);
    let bytes = functions("run", 0, &[b], true);
    let err = decode(&bytes, INTERFACE)
        .unwrap()
        .paths("run", &[], &Storage::new())
        .err()
        .unwrap();
    assert!(err.to_string().contains("unrecognized event topics vector"));
}

#[test]
fn floating_point_locals_are_outside_the_numeric_model() {
    let bytes = functions("run", 0, &[body(&[ValType::F32], &[I::I64Const(4)])], false);
    assert!(error(&bytes).contains("unsupported local type"));
}

#[test]
fn non_val_signatures_are_rejected_before_decoding_the_body() {
    let mut m = Module::new();
    let mut t = TypeSection::new();
    t.ty().function([I32], [I64]);
    m.section(&t);
    assert!(error(&m.finish()).contains("unsupported signature"));
}

#[test]
fn data_segments_cannot_supply_unmodeled_state() {
    let mut m = Module::new();
    m.section(&wasm_encoder::DataSection::new());
    assert!(error(&m.finish()).contains("unsupported Wasm section"));
}

#[test]
fn duplicate_metadata_is_ambiguous() {
    let mut m = Module::new();
    abi(&mut m, "run");
    abi(&mut m, "run");
    assert!(error(&m.finish()).contains("duplicate custom section"));
}

#[test]
fn replay_requires_the_declared_host_interface() {
    assert!(error(&Module::new().finish()).contains("wrong host interface"));
}

#[test]
fn xdr_and_exports_must_have_the_same_names() {
    let bytes = functions("swap", 0, &[body(&[], &[I::I64Const(4)])], false);
    assert!(error(&bytes).contains("unexpected Wasm exports"));
}

#[test]
fn calling_an_export_recursively_is_rejected_before_execution() {
    let bytes = functions("run", 0, &[body(&[], &[I::Call(0)])], false);
    assert!(error(&bytes).contains("only final calls"));
}

#[test]
fn unreferenced_guest_code_is_rejected() {
    let b = body(&[], &[I::I64Const(4)]);
    let leaf = body(&[], &[I::I64Const(3)]);
    let bytes = functions("run", 0, &[b, leaf], false);
    assert!(error(&bytes).contains("unexpected unused"));
}

#[test]
fn argument_count_must_agree_with_the_custom_section() {
    let bytes = functions("run", 1, &[body(&[], &[I::I64Const(4)])], false);
    assert!(error(&bytes).contains("wrong entry point type"));
}

fn manifest(name: &str, args: &[&str], keys: &[&str]) -> String {
    let spec: Vec<Contract> = serde_json::from_value(serde_json::json!([{
        "name":name, "args":args,"keys":keys,"clauses":[]
    }]))
    .unwrap();
    verify(&[], &spec, None).unwrap_err().to_string()
}

#[test]
fn a_forged_address_constructor_requires_a_single_owner_argument() {
    assert!(manifest("__constructor", &[], &[]).contains("invalid address constructor"));
}

#[test]
fn a_forged_argument_must_still_be_an_identifier() {
    assert!(manifest("call", &["0bad"], &[]).contains("invalid arguments"));
}

#[test]
fn replay_validates_the_storage_symbol_alphabet() {
    assert!(manifest("increment", &[], &["not key"]).contains("invalid storage key"));
}

#[test]
fn a_malformed_emitted_symbol_is_reported_without_crashing_the_diagnostic() {
    use wasm_encoder::Encode;
    let source = r#"#![dialect(Rust)]
    #[contract] pub fn signal()->u32
        emits { zz }
        ensures { result == 1 }
    { events::emit("zz",1); 1 }"#;
    let m = rattle_soroban::compile(source, true).unwrap();
    let mut wasm = m.wasm;
    let mut original = vec![];
    let mut malformed = vec![];
    I::I64Const(((63 * 64 + 63) << 8) | 14).encode(&mut original);
    I::I64Const(((63 * 64) << 8) | 14).encode(&mut malformed);
    let start = wasm
        .windows(original.len())
        .position(|v| v == original)
        .unwrap();
    wasm[start..start + original.len()].copy_from_slice(&malformed);
    let reason = verify(&wasm, &m.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(reason.contains("0xfc00e"), "{reason}");
}

#[test]
fn the_reserved_old_binding_is_invalid_even_in_a_saved_constructor() {
    assert!(manifest("__constructor", &["old"], &[]).contains("invalid address constructor"));
}

#[test]
fn the_result_binding_cannot_replace_the_owner_on_replay() {
    assert!(manifest("__constructor", &["result"], &[]).contains("invalid address constructor"));
}

#[test]
fn reloaded_inequalities_keep_both_endpoints_and_direction() {
    let s = r#"#![dialect(Rust)]
#[contract] pub fn at_least_one(x:u32)->u32
    requires { x >= 1 }
    ensures { result != 0 }
    ensures { result >= 1 }
    { x }"#;
    let m = rattle_soroban::compile(s, true).unwrap();
    let encoded = serde_json::to_string(&m.checks.unwrap().contracts).unwrap();
    let spec: Vec<Contract> = serde_json::from_str(&encoded).unwrap();
    verify(&m.wasm, &spec, None).unwrap();
}
