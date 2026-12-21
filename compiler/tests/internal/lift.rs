//! Check the lifter on its own, after the byte-for-byte replay gate.
use super::*;

fn program() -> Program {
    crate::soroban::build("#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn value()->u32{1}")
        .unwrap()
}

#[test]
fn the_end_of_a_branch_cannot_terminate_a_loop_condition() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    let mut ops = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x0b], 0));
    let error = read(&mut ops, &p, &layout, W::I64Eqz).unwrap_err();
    assert!(error.contains("method instruction"), "{error}");
}

#[test]
fn unexpected_method_instructions_are_errors_instead_of_truncating_the_lift() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    // An unexpected i64.const 1 immediately before the correct end.
    let mut ops = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x42, 1, 0x0b], 0));
    let error = read(&mut ops, &p, &layout, W::End).unwrap_err();
    assert!(error.contains("method instruction"), "{error}");
}

#[test]
fn canonical_nested_control_flow_lifts_back_to_the_original_methods() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
fn select(n: u32) -> u32 {
    if n == 0 { return 1; }
    n
}
#[contract]
pub fn visit(xs: Vec<u32>) {
    for i in 0..xs.len() {
        let x = xs.get_unchecked(i);
        let chosen = select(x);
        ensure!(chosen > 0);
    }
}
"#,
    )
    .unwrap();
    let (bytes, _) = encode(&p).unwrap();
    let original = p.methods.clone();
    // The public replay entry point checks the entire module before lifting.
    let mut changed = bytes.clone();
    changed.push(0);
    assert!(decode(&mut p, &changed)
        .unwrap_err()
        .contains("canonical module"));
    decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original[0].code);
    assert_eq!(p.methods[1].code, original[1].code);
}

#[test]
fn an_instruction_after_the_method_end_is_rejected() {
    let p = program();
    let (_, layout) = encode(&p).unwrap();
    let ops = OperatorsReader::new(wasmparser::BinaryReader::new(&[0x0b, 0x01], 0));
    let err = method(ops, &p, &layout).unwrap_err();
    assert!(err.contains("trailing method instructions"), "{err}");
}
