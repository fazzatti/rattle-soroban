//! Structural checks on an externally built protocol-30 contract. Read
//! Wasm and XDR directly so SDK types need no equivalent in the dialect.
//! These checks neither instantiate a guest nor prove its behavior.
use super::*;
use soroban_env_common::meta;
use std::io::Cursor;
use stellar_xdr::{Limited, Limits, ReadXdr, ScSpecEntry};
use wasmparser::{
    ExternalKind, FuncType, Parser, Payload, TypeRef, ValType, Validator, WasmFeatures,
};

/// A decoded guest interface. The specification retains field order, event
/// schemas, documentation and library names. Section order is immaterial.
#[derive(Debug)]
pub struct SdkArtifact {
    pub functions: BTreeMap<String, usize>,
    pub imports: BTreeSet<&'static str>,
    pub specification: BTreeSet<ScSpecEntry>,
}

fn shape(ty: &FuncType, label: &str) -> Res<usize> {
    if ty.params().len() > 32
        || ty.params().iter().any(|t| *t != ValType::I64)
        || ty.results() != [ValType::I64]
    {
        return Err(format!(
            "{label} must accept at most 32 i64 arguments and return one i64"
        ));
    }
    Ok(ty.params().len())
}

pub(super) fn entries(data: &[u8]) -> Res<Vec<ScSpecEntry>> {
    let mut cursor = Limited::new(
        Cursor::new(data),
        Limits {
            depth: 64,
            len: data.len(),
        },
    );
    let mut entries = vec![];
    while (cursor.inner.position() as usize) < data.len() {
        let entry = ScSpecEntry::read_xdr(&mut cursor)
            .map_err(|e| format!("invalid contractspecv0: {e}"))?;
        entries.push(entry);
    }
    Ok(entries)
}

/// Check the Wasm feature set, protocol metadata, production imports and
/// signatures on both sides of the SDK's function table. A successful
/// inspection does not check ledger limits, host execution or postconditions.
pub fn inspect_sdk_wasm(wasm: &[u8]) -> Res<SdkArtifact> {
    let features = (WasmFeatures::WASM1 | WasmFeatures::SIGN_EXTENSION | WasmFeatures::BULK_MEMORY)
        - WasmFeatures::FLOATS;
    Validator::new_with_features(features)
        .validate_all(wasm)
        .map_err(|e| format!("invalid Soroban Wasm: {e}"))?;
    let mut types = vec![];
    let mut functions = vec![];
    let mut imports = BTreeSet::new();
    let mut exports = BTreeMap::new();
    let mut specification = BTreeSet::new();
    let mut metadata = false;
    // Validation above guarantees section ordering, valid function and
    // type indices and decodable sections. No Wasm is executed here.
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::TypeSection(list) => {
                types.extend(list.into_iter_err_on_gc_types().map(Result::unwrap))
            }
            Payload::ImportSection(list) => {
                for import in list {
                    let record = import.unwrap();
                    let TypeRef::Func(index) = record.ty else {
                        return Err("only Soroban host functions may be imported".into());
                    };
                    let (id, _, _, args, _) = catalog(record.module, record.name)?;
                    if shape(&types[index as usize], id)? != args.len() {
                        return Err(format!("wrong argument count for host import {id}"));
                    }
                    imports.insert(*id);
                    functions.push(index);
                }
            }
            Payload::FunctionSection(list) => {
                functions.extend(list.into_iter().map(Result::unwrap))
            }
            Payload::ExportSection(list) => {
                for export in list {
                    let entry = export.unwrap();
                    if entry.kind == ExternalKind::Func {
                        let sig = &types[functions[entry.index as usize] as usize];
                        let arity = shape(sig, entry.name)?;
                        exports.insert(entry.name.to_owned(), arity);
                    }
                }
            }
            Payload::StartSection { .. } => {
                return Err("a Soroban contract cannot have a start function".into())
            }
            Payload::CustomSection(s) if s.name() == meta::ENV_META_V0_SECTION_NAME => {
                if metadata || s.data() != meta::XDR.as_slice() {
                    return Err("expected one protocol 30 contractenvmetav0 entry".into());
                }
                metadata = true;
            }
            Payload::CustomSection(s) if s.name() == "contractspecv0" => {
                specification.extend(entries(s.data())?)
            }
            _ => {}
        }
    }
    if !metadata {
        return Err("missing contractenvmetav0".into());
    }
    let mut methods = BTreeMap::new();
    for entry in &specification {
        if let ScSpecEntry::FunctionV0(f) = entry {
            let name = f
                .name
                .0
                .to_utf8_string()
                .map_err(|_| "non-UTF-8 SDK function name")?;
            if methods.insert(name.clone(), f.inputs.len()).is_some() {
                return Err(format!("conflicting declarations for {name}"));
            }
        }
    }
    if methods.is_empty() {
        return Err("no SDK function in contractspecv0".into());
    }
    if exports != methods {
        return Err(format!(
            "Wasm functions {exports:?} disagree with contractspecv0 {methods:?}"
        ));
    }
    Ok(SdkArtifact {
        functions: exports,
        imports,
        specification,
    })
}

fn catalog(module: &str, name: &str) -> Res<&'static host::Import> {
    host::IMPORTS
        .iter()
        .find(|api| api.1 != "t" && (api.1, api.2) == (module, name))
        .ok_or_else(|| format!("unknown host import {module}.{name}"))
}
