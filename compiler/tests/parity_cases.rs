//! Check the Rattle fixtures and replay their proofs against the emitted Wasm.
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
fn specs() {
    check(include_str!("parity/specs/contract.rt"));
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

#[test]
fn choices() {
    check(include_str!("parity/choices/contract.rt"));
}

#[test]
fn streams() {
    check(include_str!("parity/streams/contract.rt"));
}

#[test]
fn pickup() {
    check(include_str!("../../examples/pickup/pickup.rt"));
}

#[test]
fn shipping() {
    check(include_str!("../../examples/shipping/shipping.rt"));
}

#[test]
fn traits() {
    check(include_str!("parity/traits/contract.rt"));
}

#[test]
fn modules() {
    check(include_str!("parity/modules/contract.rt"));
}

#[test]
fn generics() {
    check(include_str!("parity/generics/contract.rt"));
}

#[test]
fn extensions() {
    check(include_str!("parity/extensions/contract.rt"));
}

#[test]
fn builders() {
    check(include_str!("parity/builders/contract.rt"));
}

#[test]
fn asset() {
    check(include_str!("parity/asset/contract.rt"));
}

#[test]
fn credits() {
    check(include_str!("../../examples/credits/credits.rt"));
}

#[test]
fn eventmaps() {
    check(include_str!("parity/eventmaps/contract.rt"));
}

#[test]
fn stock_quantities() {
    check(include_str!("../../examples/quantity/quantity.rt"));
}

#[test]
fn roster() {
    check(include_str!("../../examples/roster/roster.rt"));
}

#[test]
fn files() {
    check_import(include_str!("parity/files/contract.rt"));
}

#[test]
fn desk() {
    check_import(include_str!("parity/files/desk.rt"));
}

fn check_import(input: &str) {
    let dir = std::path::Path::new("tests/parity/files");
    let (source, inputs) = rattle_soroban::embed_contract_files(input.into(), dir, dir).unwrap();
    assert_eq!(inputs.len(), 1);
    check(&source);
}

#[test]
fn xdrparts() {
    check(include_str!("parity/xdrparts/contract.rt"));
}

#[test]
fn arrays() {
    check(include_str!("parity/arrays/contract.rt"));
}

#[test]
fn patterns() {
    check(include_str!("parity/patterns/contract.rt"));
}

#[test]
fn pace() {
    check(include_str!("../../examples/pace/pace.rt"));
}

#[test]
fn outcomes() {
    check(include_str!("parity/outcomes/contract.rt"));
}

#[test]
fn slices() {
    check(include_str!("parity/slices/contract.rt"));
}

#[test]
fn ranking() {
    check(include_str!("parity/ranking/contract.rt"));
}

#[test]
fn removal() {
    check(include_str!("parity/removal/contract.rt"));
}

#[test]
fn directory() {
    check(include_str!("parity/directory/contract.rt"));
}

#[test]
fn token_tools() {
    check(include_str!("parity/token_tools/contract.rt"));
}

#[test]
fn duets() {
    check(include_str!("parity/duets/contract.rt"));
}

#[test]
fn backlog() {
    check(include_str!("parity/backlog/contract.rt"));
}

#[test]
fn coordinates() {
    check(include_str!("parity/coordinates/contract.rt"));
}

#[test]
fn trails() {
    check(include_str!("parity/trails/contract.rt"));
}

#[test]
fn mosaic() {
    check(include_str!("parity/mosaic/contract.rt"));
}

#[test]
fn bands() {
    check(include_str!("parity/bands/contract.rt"));
}

#[test]
fn pivots() {
    check(include_str!("parity/pivots/contract.rt"));
}

#[test]
fn offcuts() {
    check(include_str!("parity/offcuts/contract.rt"));
}

#[test]
fn sdkextras() {
    check(include_str!("parity/sdkextras/contract.rt"));
}

#[test]
fn cells() {
    check(include_str!("parity/cells/contract.rt"));
}

#[test]
fn codec() {
    check(include_str!("parity/codec/contract.rt"));
}

#[test]
fn receivers() {
    check(include_str!("parity/receivers/contract.rt"));
}

#[test]
fn macros() {
    check(include_str!("parity/macros/contract.rt"));
}

#[test]
fn wallet() {
    check(include_str!("parity/wallet/contract.rt"));
}

#[test]
fn revisions() {
    check(include_str!("parity/revisions/contract.rt"));
}

#[test]
fn batching() {
    check(include_str!("parity/batching/contract.rt"));
}

#[test]
fn alphabet() {
    check(include_str!("parity/alphabet/contract.rt"));
}

#[test]
fn divisors() {
    check(include_str!("parity/divisors/contract.rt"));
}

#[test]
fn dispatch() {
    check(include_str!("parity/dispatch/contract.rt"));
}

#[test]
fn indexing() {
    check(include_str!("parity/indexing/contract.rt"));
}

#[test]
fn tickets() {
    check(include_str!("parity/tickets/contract.rt"));
}

#[test]
fn counters() {
    check(include_str!("parity/counters/contract.rt"));
}

#[test]
fn parcels() {
    check(include_str!("parity/parcels/contract.rt"));
}

#[test]
fn inscriptions() {
    check(include_str!("parity/inscriptions/contract.rt"));
}

#[test]
fn parsing() {
    check(include_str!("parity/parsing/contract.rt"));
}

#[test]
fn chains() {
    check(include_str!("parity/chains/contract.rt"));
}

#[test]
fn reservations() {
    check(include_str!("parity/reservations/contract.rt"));
}

#[test]
fn spans() {
    check(include_str!("parity/spans/contract.rt"));
}

#[test]
fn ring() {
    check(include_str!("parity/ring/contract.rt"));
}

#[test]
fn slots() {
    check(include_str!("parity/slots/contract.rt"));
}

#[test]
fn drafts() {
    check(include_str!("parity/drafts/contract.rt"));
}

#[test]
fn routes() {
    check(include_str!("parity/routes/contract.rt"));
}

#[test]
fn fields() {
    check(include_str!("parity/fields/contract.rt"));
}

#[test]
fn margins() {
    check(include_str!("parity/margins/contract.rt"));
}

#[test]
fn editions() {
    check(include_str!("parity/editions/contract.rt"));
}

#[test]
fn handoff() {
    check(include_str!("parity/handoff/contract.rt"));
}

#[test]
fn transforms() {
    check(include_str!("parity/transforms/contract.rt"));
}

#[test]
fn priority() {
    check(include_str!("parity/priority/contract.rt"));
}

#[test]
fn windows() {
    check(include_str!("parity/windows/contract.rt"));
}

#[test]
fn assembly() {
    check(include_str!("parity/assembly/contract.rt"));
}

#[test]
fn buffers() {
    check(include_str!("parity/buffers/contract.rt"));
}

#[test]
fn awards() {
    check(include_str!("parity/awards/contract.rt"));
}

#[test]
fn schemas() {
    check(include_str!("parity/schemas/contract.rt"));
}

#[test]
fn compat() {
    check(include_str!("parity/compat/contract.rt"));
}

#[test]
fn presence() {
    check(include_str!("parity/presence/contract.rt"));
}

#[test]
fn keywords() {
    check(include_str!("parity/keywords/contract.rt"));
}
