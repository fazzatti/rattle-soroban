//! Compare the other contract sections independently from the ABI.
//! Code bytes and toolchain provenance can differ between the two guests.
use rattle_soroban::{COMPILER_VERSION, SDK_COMPATIBILITY_VERSION};
use soroban_sdk::xdr::{Limited, Limits, ReadXdr, ScMetaEntry};
use std::io::Cursor;
use wasmparser::{Parser, Payload};

fn sections<'a>(wasm: &'a [u8], name: &str) -> Vec<&'a [u8]> {
    Parser::new(0)
        .parse_all(wasm)
        .filter_map(|item| match item.unwrap() {
            Payload::CustomSection(section) if section.name() == name => Some(section.data()),
            _ => None,
        })
        .collect()
}

fn entries(wasm: &[u8]) -> Vec<ScMetaEntry> {
    let mut all = Vec::new();
    for data in sections(wasm, "contractmetav0") {
        let mut input = Limited::new(Cursor::new(data), Limits::none());
        while input.inner.position() < data.len() as u64 {
            all.push(ScMetaEntry::read_xdr(&mut input).unwrap());
        }
    }
    all.sort();
    all
}

pub(super) fn metadata(name: &str, rust: &[u8], rattle: &[u8]) {
    let env = sections(rust, "contractenvmetav0");
    assert_eq!(env.len(), 1, "expected an SDK protocol requirement");
    assert_eq!(
        sections(rattle, "contractenvmetav0"),
        env,
        "{name} environment diverged"
    );
    let mut meta = entries(rust);
    // Remove one occurrence of each Rust toolchain label. The SDK can
    // append its Git revision to the package version after a '#'.
    for key in ["rsver", "rssdkver", "cliver"] {
        let index = meta
            .iter()
            .position(|ScMetaEntry::ScMetaV0(m)| m.key.as_slice() == key.as_bytes())
            .unwrap_or_else(|| panic!("missing Rust build provenance {key} in {name}"));
        let ScMetaEntry::ScMetaV0(entry) = meta.remove(index);
        if key == "rssdkver" {
            let sdk = entry.val.to_utf8_string().unwrap();
            assert_eq!(
                sdk.split('#').next().unwrap(),
                SDK_COMPATIBILITY_VERSION,
                "{name} Rust SDK version diverged"
            );
        }
    }
    assert_eq!(
        sections(rattle, "contractmetav0").len(),
        1,
        "{name} must have a single direct metadata section"
    );
    let mut direct = entries(rattle);
    for (key, expected) in [
        ("rattlever", COMPILER_VERSION),
        ("sdkcompat", SDK_COMPATIBILITY_VERSION),
    ] {
        let mut found = Vec::new();
        direct.retain(|ScMetaEntry::ScMetaV0(entry)| {
            if entry.key.as_slice() != key.as_bytes() {
                return true;
            }
            found.push(entry.val.to_utf8_string().unwrap());
            false
        });
        assert_eq!(found, [expected], "{name} invalid direct provenance {key}");
    }
    assert_eq!(direct, meta, "{name} metadata diverged");
}
