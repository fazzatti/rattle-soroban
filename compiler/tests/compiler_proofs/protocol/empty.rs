//! An SDK empty constructor is still a fresh, fallible host operation.
//! Compare every argument and both returned handles before the tuple pack.
use super::*;
use wasm_encoder::{CodeSection, Encode, Instruction, RawSection, SectionId};

const SOURCE: &str = r#"#![dialect(Rust)]
    #![soroban]
    use soroban_sdk::{contract, contractimpl, Bytes, Env, Vec};
    #[contract] pub struct Empty;
    #[contractimpl] impl Empty {
        pub fn literal(e: Env) -> Bytes reads {} {
            Bytes::from_slice(&e, b"X")
        }
        pub fn pair(e: Env, n: u32) -> (Vec<u32>, Bytes, u32) reads {} {
            (Vec::<u32>::new(&e), Bytes::new(&e), n)
        }
    }"#;

fn pair(bytes: &[u8]) -> Claim {
    let module = Module::with_imports(bytes, &[("b", "3", 2), ("v", "g", 2)]);
    let n = raw("n");
    let mut t = Trace::new();
    t.require(tag(&n, 4));
    let vector = t.empty(1, 75);
    let bytes = t.empty(0, 72);
    let out = t.vector(1, &[vector, bytes, n.clone()]);
    t.finish(&module, "pair", &[n], out)
}

#[test]
fn both_bulk_constructors_keep_zero_ranges_distinct_replies_and_abort_order() {
    pair(&artifact(SOURCE)).prove("empty pair, argument checks and all three host failures");
}

#[test]
fn constructors_without_a_matching_bulk_import_stay_nullary() {
    let source = r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract, contractimpl, Bytes, Env, Vec};
        #[contract] pub struct Empty;
        #[contractimpl] impl Empty {
            pub fn list(e: Env) -> Vec<u32> reads {} { Vec::<u32>::new(&e) }
            pub fn data(e: Env) -> Bytes reads {} { Bytes::new(&e) }
        }"#;
    let bytes = artifact(source);
    let module = Module::with_imports(&bytes, &[("v", "_", 0), ("b", "4", 0)]);
    for (name, import, kind) in [("list", 0, 75), ("data", 1, 72)] {
        let mut t = Trace::new();
        let out = t.object(import, &[], kind);
        t.finish(&module, name, &[], out).prove(name);
    }
}

#[test]
fn explicit_host_calls_keep_their_identity_alongside_both_bulk_imports() {
    let source = SOURCE.replace(
        "Vec::<u32>::new(&e), Bytes::new(&e)",
        "host::vec_new(), host::bytes_new()",
    );
    let bytes = artifact(&source);
    let module = Module::with_imports(
        &bytes,
        &[("b", "3", 2), ("v", "_", 0), ("b", "4", 0), ("v", "g", 2)],
    );
    let n = raw("n");
    let mut t = Trace::new();
    t.require(tag(&n, 4));
    let vector = t.object(1, &[], 75);
    let data = t.object(2, &[], 72);
    let out = t.vector(3, &[vector, data, n.clone()]);
    t.finish(&module, "pair", &[n], out)
        .prove("explicit named constructors");
}

// Tagged one has a longer LEB encoding than tagged zero. Rebuild just the
// code section lengths, whether the target is in a helper or the export.
fn nonempty(bytes: &[u8], import: u32) -> Vec<u8> {
    let mut sections = vec![];
    let mut code = CodeSection::new();
    let mut changes = 0;
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        if let Some(section) = payload.as_section() {
            sections.push(section);
        }
        let Payload::CodeSectionEntry(body) = payload else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let mut raw = bytes[body.range()].to_vec();
        for window in ops.windows(3) {
            let [(Operator::I64Const { value: 4 }, _), (Operator::I64Const { value: 4 }, at), (Operator::Call { function_index }, _)] =
                window
            else {
                continue;
            };
            if *function_index == import {
                let start = at - body.range().start;
                assert_eq!(&raw[start..start + 2], &[0x42, 4]);
                let mut one = Vec::new();
                Instruction::I64Const((1 << 32) | 4).encode(&mut one);
                raw.splice(start..start + 2, one);
                changes += 1;
            }
        }
        code.raw(&raw);
    }
    assert_eq!(changes, 1, "expected exactly one empty constructor");
    let mut module = wasm_encoder::Module::new();
    for (id, range) in sections {
        if id == SectionId::Code as u8 {
            module.section(&code);
        } else {
            module.section(&RawSection {
                id,
                data: &bytes[range],
            });
        }
    }
    module.finish()
}

#[test]
fn reading_one_element_changes_the_request_even_when_the_host_returns_the_same_word() {
    let original = artifact(SOURCE);
    for (import, watch) in [(1, 0), (0, 1)] {
        let mutant = nonempty(&original, import);
        let witness = pair(&mutant).witness();
        let before = witness.replay(&original, "pair", watch);
        let after = witness.replay(&mutant, "pair", watch);
        assert_eq!(before.args, [4, 4]);
        assert_eq!(after.args, [4, (1u64 << 32) | 4]);
    }
}
