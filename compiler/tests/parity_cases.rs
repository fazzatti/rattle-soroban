//! Fast feedback for the public paired fixtures, including their proof rules.
//! The separate test-parity target also invokes upstream Rattle and runs
//! the independently compiled Rust and Rattle artifacts in Stellar hosts.
use rattle_soroban::{compile, compile_unverified, verifier::verify};

fn check(source: &str) {
    let module = compile(source, true).unwrap();
    assert_eq!(module.wasm, compile_unverified(source).unwrap().wasm);
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn arithmetic() {
    check(include_str!("parity/arithmetic/contract.rt"));
}

#[test]
fn limits() {
    check(include_str!("parity/limits/contract.rt"));
}

#[test]
fn wide() {
    check(include_str!("parity/wide/contract.rt"));
}

#[test]
fn journal() {
    check(include_str!("parity/journal/contract.rt"));
}

#[test]
fn state() {
    check(include_str!("parity/state/contract.rt"));
}

#[test]
fn vectors() {
    check(include_str!("parity/vectors/contract.rt"));
}

#[test]
fn maps() {
    check(include_str!("parity/maps/contract.rt"));
}

#[test]
fn buffer() {
    check(include_str!("parity/buffer/contract.rt"));
}

#[test]
fn fixed() {
    check(include_str!("parity/fixed/contract.rt"));
}

#[test]
fn values() {
    check(include_str!("parity/values/contract.rt"));
}

#[test]
fn routing() {
    check(include_str!("parity/routing/contract.rt"));
}

#[test]
fn access() {
    check(include_str!("parity/access/contract.rt"));
}

#[test]
fn random() {
    check(include_str!("parity/random/contract.rt"));
}

#[test]
fn leases() {
    check(include_str!("parity/leases/contract.rt"));
}

#[test]
fn factory() {
    check(include_str!("parity/factory/contract.rt"));
}

#[test]
fn signatures() {
    check(include_str!("parity/signatures/contract.rt"));
}

#[test]
fn fallible() {
    check(include_str!("parity/fallible/contract.rt"));
}

#[test]
fn account() {
    check(include_str!("parity/account/contract.rt"));
}

#[test]
fn cross() {
    check(include_str!("parity/cross/contract.rt"));
}

#[test]
fn nested() {
    check(include_str!("parity/nested/contract.rt"));
}

#[test]
fn words() {
    check(include_str!("parity/words/contract.rt"));
}

#[test]
fn amounts() {
    check(include_str!("parity/amounts/contract.rt"));
}

#[test]
fn literals() {
    check(include_str!("parity/literals/contract.rt"));
}

#[test]
fn clients() {
    check(include_str!("parity/clients/contract.rt"));
}

#[test]
fn diagnostics() {
    check(include_str!("parity/diagnostics/contract.rt"));
}

#[test]
fn payloads() {
    check(include_str!("parity/payloads/contract.rt"));
}

#[test]
fn tokens() {
    check(include_str!("parity/tokens/contract.rt"));
}

#[test]
fn representations() {
    check(include_str!("parity/representations/contract.rt"));
}

#[test]
fn scalars() {
    check(include_str!("parity/scalars/contract.rt"));
}

#[test]
fn groups() {
    check(include_str!("parity/groups/contract.rt"));
}

#[test]
fn records() {
    check(include_str!("parity/records/contract.rt"));
}

#[test]
fn a_saved_then_read_value_uses_one_instruction_and_replays_both_steps() {
    use wasmparser::{Operator, Parser, Payload};
    let module = compile(include_str!("parity/journal/contract.rt"), true).unwrap();
    let mut saw_tee = false;
    for section in Parser::new(0).parse_all(&module.wasm) {
        let Payload::CodeSectionEntry(body) = section.unwrap() else {
            continue;
        };
        let mut previous = None;
        for op in body.get_operators_reader().unwrap() {
            let op = op.unwrap();
            if let (
                Some(Operator::LocalSet { local_index: saved }),
                Operator::LocalGet { local_index: read },
            ) = (&previous, &op)
            {
                assert_ne!(saved, read, "redundant local.set followed by local.get");
            }
            saw_tee |= matches!(op, Operator::LocalTee { .. });
            previous = Some(op);
        }
    }
    assert!(saw_tee);
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn replay_rejects_a_valid_module_that_saves_to_another_local() {
    use wasmparser::{Operator, Parser, Payload, Validator};
    let module = compile(include_str!("parity/journal/contract.rt"), true).unwrap();
    let mut changed = module.wasm.clone();
    let mut replaced = false;
    'code: for section in Parser::new(0).parse_all(&module.wasm) {
        let Payload::CodeSectionEntry(body) = section.unwrap() else {
            continue;
        };
        let mut ops = body.get_operators_reader().unwrap();
        while !ops.eof() {
            let (op, start) = ops.read_with_offset().unwrap();
            if let Operator::LocalTee {
                local_index: 1..=127,
            } = op
            {
                // Local zero exists and all method locals are i64.
                changed[start + 1] = 0;
                replaced = true;
                break 'code;
            }
        }
    }
    assert!(replaced);
    Validator::new().validate_all(&changed).unwrap();
    let error = verify(&changed, &module.checks.unwrap().contracts, None).unwrap_err();
    assert!(error
        .to_string()
        .contains("differs from the canonical module"));
}
