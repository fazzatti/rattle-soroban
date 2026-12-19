//! Decode the finished artifact without trusting the emitter's IR or XDR.
use super::{require, Result};
use std::collections::{BTreeMap, BTreeSet};
use wasmparser::{
    BlockType, ExternalKind, FunctionBody, Operator, Parser, Payload, TypeRef, ValType, Validator,
    WasmFeatures,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Host {
    Has,
    Get,
    Put,
    Auth,
    VecNew,
    VecPush,
    Event,
}

pub(super) struct Function<'a> {
    pub arity: usize,
    pub locals: Vec<u32>,
    pub ops: Vec<Operator<'a>>,
    // A false if jumps to its else arm or beyond its end. An else
    // reached from the true arm jumps beyond the corresponding end.
    pub jump: BTreeMap<usize, usize>,
}

pub struct Module<'a> {
    pub(super) imports: Vec<Host>,
    pub(super) exports: BTreeMap<String, usize>,
    pub(super) functions: Vec<Function<'a>>,
}

fn function(body: FunctionBody<'_>, arity: usize) -> Result<Function<'_>> {
    use Operator::*;
    let mut locals = Vec::new();
    for decl in body.get_locals_reader()? {
        let (count, ty) = decl?;
        let width = match ty {
            ValType::I32 => 32,
            ValType::I64 => 64,
            _ => return Err("unsupported local type".into()),
        };
        require(locals.len() + count as usize <= 1024, "too many locals")?;
        locals.extend(std::iter::repeat_n(width, count as usize));
    }

    let mut ops = Vec::new();
    let mut pending = Vec::new();
    let mut jump = BTreeMap::new();
    for item in body.get_operators_reader()? {
        let op = item?;
        let pc = ops.len();
        // Whitelist the entire body, including unreachable code. The full
        // validator has already checked control nesting, stack and indices.
        match op {
            If {
                blockty: BlockType::Empty | BlockType::Type(ValType::I32 | ValType::I64),
            } => {
                pending.push(pc);
            }
            Else => {
                jump.insert(pending.pop().ok_or("unexpected else")?, pc + 1);
                pending.push(pc);
            }
            End => {
                if let Some(start) = pending.pop() {
                    jump.insert(start, pc + 1);
                }
            }
            // Internal calls are restricted below, once all exports are known.
            Call { .. }
            | Unreachable
            | Nop
            | Drop
            | LocalGet { .. }
            | LocalSet { .. }
            | LocalTee { .. }
            | I32Const { .. }
            | I64Const { .. }
            | I32Eqz
            | I64Eqz
            | I32Eq
            | I64Eq
            | I32Ne
            | I64Ne
            | I64LtU
            | I64GtU
            | I64LeU
            | I64GeU
            | I64Add
            | I64And
            | I64Or
            | I64Shl
            | I64ShrU
            | I32WrapI64 => {}
            _ => return Err(format!("unsupported opcode {op:?}").into()),
        }
        ops.push(op);
    }
    Ok(Function {
        arity,
        locals,
        ops,
        jump,
    })
}

fn word(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_be_bytes());
}

fn xdr_name(out: &mut Vec<u8>, name: &str) {
    word(out, name.len() as u32);
    out.extend(name.as_bytes());
    out.resize(out.len().next_multiple_of(4), 0);
}

fn expected_interface(signatures: &[(&str, &[String])]) -> Vec<u8> {
    let mut expected = Vec::new();
    for (name, args) in signatures {
        // The address constructor has one Address input and no output.
        let constructor = *name == "__constructor";
        word(&mut expected, 0);
        word(&mut expected, 0);
        xdr_name(&mut expected, name);
        word(&mut expected, args.len() as u32);
        for arg in *args {
            word(&mut expected, 0);
            xdr_name(&mut expected, arg);
            word(&mut expected, if constructor { 19 } else { 4 });
        }
        if constructor {
            word(&mut expected, 0);
        } else {
            word(&mut expected, 1);
            word(&mut expected, 4);
        }
    }
    expected
}

/// Validate a core Wasm module and bind every defined function to an expected
/// Soroban signature. No start function, tables, other arities or host I/O.
pub fn decode<'a>(wasm: &'a [u8], signatures: &[(&str, &[String])]) -> Result<Module<'a>> {
    Validator::new_with_features(WasmFeatures::WASM1).validate_all(wasm)?;
    let mut types = Vec::new();
    let mut imports = Vec::new();
    let mut arities = Vec::new();
    let mut functions = Vec::new();
    let mut exports = BTreeMap::new();
    let mut custom = BTreeMap::new();

    for part in Parser::new(0).parse_all(wasm) {
        match part? {
            Payload::Version { .. } | Payload::End(_) | Payload::CodeSectionStart { .. } => {}
            Payload::TypeSection(section) => {
                for entry in section.into_iter_err_on_gc_types() {
                    let ty = entry?;
                    require(
                        ty.params().iter().all(|v| *v == ValType::I64)
                            && ty.results() == [ValType::I64],
                        "unsupported signature",
                    )?;
                    types.push(ty.params().len());
                }
            }
            Payload::ImportSection(section) => {
                for entry in section {
                    let import = entry?;
                    let (kind, ty, arity) = match (import.module, import.name, import.ty) {
                        ("l", "0", TypeRef::Func(i)) => (Host::Has, i, 2),
                        ("l", "1", TypeRef::Func(i)) => (Host::Get, i, 2),
                        ("l", "_", TypeRef::Func(i)) => (Host::Put, i, 3),
                        ("a", "0", TypeRef::Func(i)) => (Host::Auth, i, 1),
                        ("v", "_", TypeRef::Func(i)) => (Host::VecNew, i, 0),
                        ("v", "6", TypeRef::Func(i)) => (Host::VecPush, i, 2),
                        ("x", "1", TypeRef::Func(i)) => (Host::Event, i, 2),
                        _ => {
                            return Err(format!(
                                "unexpected import {}.{}",
                                import.module, import.name
                            )
                            .into())
                        }
                    };
                    require(types[ty as usize] == arity, "wrong host call type")?;
                    require(!imports.contains(&kind), "duplicate host imports")?;
                    imports.push(kind);
                }
            }
            Payload::FunctionSection(section) => {
                for index in section {
                    arities.push(types[index? as usize]);
                }
            }
            // No allowed operator can access the module's globals or memory.
            Payload::MemorySection(_) | Payload::GlobalSection(_) => {}
            Payload::ExportSection(section) => {
                for item in section {
                    let export = item?;
                    match export.kind {
                        ExternalKind::Func => {
                            let index = (export.index as usize)
                                .checked_sub(imports.len())
                                .ok_or("cannot export an imported function")?;
                            exports.insert(export.name.to_owned(), index);
                        }
                        ExternalKind::Memory | ExternalKind::Global => {}
                        _ => return Err(format!("unexpected export {}", export.name).into()),
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let arity = arities[functions.len()];
                functions.push(function(body, arity)?);
            }
            Payload::CustomSection(section) => {
                require(
                    custom.insert(section.name(), section.data()).is_none(),
                    "duplicate custom section",
                )?;
            }
            _ => return Err("unsupported Wasm section".into()),
        }
    }
    require(
        custom.get("contractenvmetav0").copied()
            == Some(&[0, 0, 0, 0, 0, 0, 0, 26, 0, 0, 0, 0][..]),
        "wrong host interface",
    )?;
    require(
        !signatures.is_empty()
            && custom.get("contractspecv0").copied()
                == Some(expected_interface(signatures).as_slice()),
        "unexpected Soroban interface",
    )?;
    let names: BTreeSet<_> = signatures.iter().map(|(name, _)| *name).collect();
    require(
        names.len() == signatures.len()
            && exports.len() == signatures.len()
            && exports.keys().all(|name| names.contains(name.as_str())),
        "unexpected Wasm exports",
    )?;
    // The optimizer can merge similar getters into a private helper.
    // Allow only a final direct call from an export to a leaf function.
    let entries: BTreeSet<_> = exports.values().copied().collect();
    let mut helpers = BTreeSet::new();
    for (caller, f) in functions.iter().enumerate() {
        for (pc, op) in f.ops.iter().enumerate() {
            if let Operator::Call { function_index } = op {
                if let Some(target) = (*function_index as usize).checked_sub(imports.len()) {
                    require(
                        entries.contains(&caller)
                            && !entries.contains(&target)
                            && pc + 2 == f.ops.len(),
                        "only final calls from exports to private leaf helpers are supported",
                    )?;
                    helpers.insert(target);
                }
            }
        }
    }
    require(
        entries.len() + helpers.len() == functions.len(),
        "unexpected unused Wasm function",
    )?;
    for &(name, args) in signatures {
        require(
            functions[exports[name]].arity == args.len(),
            format!("{name}: wrong entry point type"),
        )?;
    }
    Ok(Module {
        imports,
        exports,
        functions,
    })
}
