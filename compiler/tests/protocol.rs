//! Round-trip the full SDK surface. Consumer tests use the official SDK
//! environment under tests/host, independent of this import inventory.
use rattle_soroban::{compile, compile_unverified, verifier::verify};
use std::collections::{BTreeMap, BTreeSet};
use stellar_xdr::{Limited, Limits, ReadXdr, ScSpecEntry, ScSpecTypeDef};
use wasmparser::{Parser, Payload, TypeRef};

#[path = "support/catalog.rs"]
mod host;
use host::API;

#[test]
fn all_two_hundred_production_imports_match_stellar_names_and_arities() {
    let (source, expected) = host::catalog();
    let bytes = compile_unverified(&source).unwrap().wasm;
    let mut actual = BTreeMap::new();
    let mut types = vec![];
    for p in Parser::new(0).parse_all(&bytes) {
        match p.unwrap() {
            Payload::TypeSection(ts) => {
                types.extend(ts.into_iter_err_on_gc_types().map(Result::unwrap))
            }
            Payload::ImportSection(items) => {
                for item in items {
                    let i = item.unwrap();
                    let TypeRef::Func(index) = i.ty else {
                        panic!("unexpected import")
                    };
                    let sig = &types[index as usize];
                    assert_eq!(sig.results(), &[wasmparser::ValType::I64]);
                    assert!(sig.params().iter().all(|t| *t == wasmparser::ValType::I64));
                    actual.insert((i.module, i.name), sig.params().len());
                }
            }
            _ => {}
        }
    }
    assert_eq!(expected.len(), 200);
    assert_eq!(actual, expected);
}

#[test]
fn every_spec_type_is_published_in_readable_stellar_xdr() {
    let source = include_str!("fixtures/builtins.rt");
    let compiled = compile(source, true).unwrap();
    verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None).unwrap();
    let section = Parser::new(0)
        .parse_all(&compiled.wasm)
        .find_map(|item| match item.unwrap() {
            Payload::CustomSection(s) if s.name() == "contractspecv0" => Some(s.data()),
            _ => None,
        })
        .unwrap();
    let mut cursor = Limited::new(std::io::Cursor::new(section), Limits::none());
    let mut types = BTreeSet::new();
    let mut entries = BTreeSet::new();
    while (cursor.inner.position() as usize) < section.len() {
        let spec = ScSpecEntry::read_xdr(&mut cursor).unwrap();
        entries.insert(spec.discriminant());
        if let ScSpecEntry::FunctionV0(f) = spec {
            for arg in f.inputs.iter() {
                types.insert(arg.type_.discriminant());
            }
            for ret in f.outputs.iter() {
                types.insert(ret.discriminant());
            }
        }
    }
    assert_eq!(types, ScSpecTypeDef::VARIANTS.into_iter().collect());
    assert_eq!(entries, ScSpecEntry::VARIANTS.into_iter().collect());
}

#[test]
fn testing_only_imports_are_unavailable_in_release_code() {
    let mut rejected = 0;
    for &(_, _, id, _, _) in API.iter().filter(|f| f.0 == "t") {
        let src = format!(
            "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn call_test(){{ host::{id}(); }}"
        );
        let message = compile_unverified(&src)
            .err()
            .expect("test host function was accepted");
        assert!(
            message.contains("unknown Soroban host function"),
            "{id}: {message}"
        );
        rejected += 1;
    }
    assert_eq!(rejected, 2);
}
