//! Encode a WebAssembly linking-format v2 object for the Stellar CLI link step.
use crate::compiler::{Function, Op, Output, Program};
use wasm_encoder::{self as wasm, Encode, Instruction as I, SymbolTable as Symbols, ValType::I64};

// soroban-env-common 26, env.json. Index in HOST is also the linker symbol index.
const HAS: u32 = 0;
const GET: u32 = 1;
const PUT: u32 = 2;
const STRING: u32 = 3;
const AUTH: u32 = 4;
const VEC_NEW: u32 = 5;
const VEC_PUSH: u32 = 6;
const EVENT: u32 = 7;
const HOST: [(&str, &str, &str, usize); 8] = [
    ("l", "0", "__has", 2),
    ("l", "1", "__get", 2),
    ("l", "_", "__put", 3),
    ("b", "i", "__string", 2),
    ("a", "0", "__require_auth", 1),
    ("v", "_", "__vec_new", 0),
    ("v", "6", "__vec_push_back", 2),
    ("x", "1", "__contract_event", 2),
];
const INSTANCE: i64 = 2;
const U32_TAG: i64 = 4;
const SYMBOL_TAG: i64 = 14;

fn symbol(s: &str) -> i64 {
    let mut bits = 0;
    for b in s.bytes() {
        let code = match b {
            b'_' => 1,
            b'0'..=b'9' => 2 + (b - b'0'),
            b'A'..=b'Z' => 12 + (b - b'A'),
            b'a'..=b'z' => 38 + (b - b'a'),
            _ => unreachable!("symbol validated by parser"),
        };
        bits = (bits << 6) | i64::from(code);
    }
    (bits << 8) | SYMBOL_TAG
}

struct Body {
    func: wasm::Function,
    calls: Vec<(u32, u32)>,
    scratch: u32,
}

impl Body {
    fn ops(&mut self, ops: &[I]) {
        for op in ops {
            self.func.instruction(op);
        }
    }

    fn call(&mut self, host: u32) {
        // R_WASM_FUNCTION_INDEX_LEB needs five bytes for in-place relocation.
        self.func.raw([0x10]);
        self.calls.push((self.func.byte_len() as u32, host));
        self.func.raw([0x80 | host as u8, 0x80, 0x80, 0x80, 0]);
    }

    fn pack(&mut self) {
        self.ops(&[I::I64Const(32), I::I64Shl, I::I64Const(U32_TAG), I::I64Or]);
    }

    fn read(&mut self, key: &str, default: u32) {
        let args = [I::I64Const(symbol(key)), I::I64Const(INSTANCE)];
        self.ops(&args);
        self.call(HAS);
        self.ops(&[
            I::I64Const(1),
            I::I64Eq,
            I::If(wasm::BlockType::Result(I64)),
        ]);
        self.ops(&args);
        self.call(GET);
        // Reject malformed or wrongly typed values instead of coercing them.
        self.ops(&[
            I::LocalTee(self.scratch),
            I::I32WrapI64,
            I::I32Const(U32_TAG as i32),
            I::I32Ne,
            I::If(wasm::BlockType::Empty),
            I::Unreachable,
            I::End,
            I::LocalGet(self.scratch),
            I::I64Const(32),
            I::I64ShrU,
            I::Else,
            I::I64Const(default.into()),
            I::End,
        ]);
    }

    fn lower(function: &Function) -> Self {
        let mut body = Self {
            func: wasm::Function::new([(function.locals + 1 - function.args.len() as u32, I64)]),
            calls: vec![],
            scratch: function.locals,
        };
        // Soroban parameters are tagged Val words. Check the entire low
        // half, including the reserved bits, before doing any ledger work.
        if let [Op::InitOwner(key)] = function.body.as_slice() {
            body.ops(&[
                I::LocalGet(0),
                I::I32WrapI64,
                I::I32Const(77),
                I::I32Ne,
                I::If(wasm::BlockType::Empty),
                I::Unreachable,
                I::End,
                I::I64Const(symbol(key)),
                I::LocalGet(0),
                I::I64Const(INSTANCE),
            ]);
            body.call(PUT);
            body.ops(&[I::End]); // put_contract_data returns Soroban Void
            return body;
        }
        for i in 0..function.args.len() as u32 {
            body.ops(&[
                I::LocalGet(i),
                I::I32WrapI64,
                I::I32Const(U32_TAG as i32),
                I::I32Ne,
                I::If(wasm::BlockType::Empty),
                I::Unreachable,
                I::End,
                I::LocalGet(i),
                I::I64Const(32),
                I::I64ShrU,
                I::LocalSet(i),
            ]);
        }
        for op in &function.body {
            match op {
                Op::Const(n) => body.ops(&[I::I64Const((*n).into())]),
                Op::Read(key, default) => body.read(key, *default),
                Op::Load(i) => body.ops(&[I::LocalGet(*i)]),
                Op::Bind(i) => body.ops(&[I::LocalSet(*i)]),
                Op::Add => body.ops(&[
                    I::I64Add,
                    I::LocalTee(body.scratch),
                    I::I64Const(u32::MAX.into()),
                    I::I64GtU,
                    I::If(wasm::BlockType::Empty),
                    I::Unreachable,
                    I::End,
                    I::LocalGet(body.scratch),
                ]),
                Op::Store(key) => {
                    body.ops(&[
                        I::LocalSet(body.scratch),
                        I::I64Const(symbol(key)),
                        I::LocalGet(body.scratch),
                    ]);
                    body.pack();
                    body.ops(&[I::I64Const(INSTANCE)]);
                    body.call(PUT);
                    body.ops(&[I::Drop]);
                }
                Op::InitOwner(_) => unreachable!("constructor handled above"),
                Op::RequireAuth(key) => {
                    body.ops(&[I::I64Const(symbol(key)), I::I64Const(INSTANCE)]);
                    body.call(GET);
                    body.call(AUTH);
                    body.ops(&[I::Drop]);
                }
                Op::Emit(topic) => {
                    body.ops(&[I::LocalSet(body.scratch)]);
                    body.call(VEC_NEW);
                    body.ops(&[I::I64Const(symbol(topic))]);
                    body.call(VEC_PUSH);
                    body.ops(&[I::LocalGet(body.scratch)]);
                    body.pack();
                    body.call(EVENT);
                    body.ops(&[I::Drop]);
                }
                Op::Literal(s) => {
                    // No heap. String-only functions have a private scratch area at 0.
                    for (i, byte) in s.bytes().enumerate() {
                        body.ops(&[
                            I::I32Const(0),
                            I::I32Const(byte.into()),
                            I::I32Store8(wasm::MemArg {
                                offset: i as u64,
                                align: 0,
                                memory_index: 0,
                            }),
                        ]);
                    }
                    body.ops(&[I::I64Const(U32_TAG), I::I64Const(s.len() as i64)]);
                    body.pack();
                    body.call(STRING);
                }
            }
        }
        if matches!(function.output, Output::U32) {
            body.pack();
        }
        body.ops(&[I::End]);
        body
    }
}

fn xdr_name(bytes: &mut Vec<u8>, name: &str) {
    bytes.extend((name.len() as u32).to_be_bytes());
    bytes.extend(name.as_bytes());
    bytes.resize(bytes.len().next_multiple_of(4), 0);
}

/// SCSpecEntry::FunctionV0, including the one-time Address constructor.
fn spec_entry(bytes: &mut Vec<u8>, f: &Function) {
    bytes.extend([0; 8]); // discriminant and empty doc string
    xdr_name(bytes, &f.name);
    bytes.extend((f.args.len() as u32).to_be_bytes());
    for arg in &f.args {
        bytes.extend(0u32.to_be_bytes()); // empty argument doc
        xdr_name(bytes, arg);
        let ty = if matches!(f.output, Output::Constructor) {
            19u32
        } else {
            4u32
        };
        bytes.extend(ty.to_be_bytes());
    }
    let output = match f.output {
        Output::Constructor => None,
        Output::U32 => Some(4u32),
        Output::String => Some(16u32),
    };
    bytes.extend(u32::from(output.is_some()).to_be_bytes());
    if let Some(ty) = output {
        bytes.extend(ty.to_be_bytes());
    }
}

fn custom(module: &mut wasm::Module, name: &str, data: &[u8]) {
    module.section(&wasm::CustomSection {
        name: name.into(),
        data: data.into(),
    });
}

pub fn emit(program: &Program) -> Vec<u8> {
    let mut module = wasm::Module::new();
    let mut types = wasm::TypeSection::new();
    let mut arities = vec![0, 2, 3, 1];
    for f in &program.0 {
        if !arities.contains(&f.args.len()) {
            arities.push(f.args.len());
        }
    }
    for &arity in &arities {
        types.ty().function(vec![I64; arity], [I64]);
    }
    let mut imports = wasm::ImportSection::new();
    imports.import(
        "env",
        "__linear_memory",
        wasm::MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        },
    );
    let mut symbols = Symbols::new();
    let external = Symbols::WASM_SYM_UNDEFINED | Symbols::WASM_SYM_EXPLICIT_NAME;
    for (i, (namespace, field, name, arity)) in HOST.iter().enumerate() {
        imports.import(
            namespace,
            field,
            wasm::EntityType::Function(arities.iter().position(|n| n == arity).unwrap() as u32),
        );
        symbols.function(external, i as u32, Some(name));
    }
    let mut functions = wasm::FunctionSection::new();
    let mut exports = wasm::ExportSection::new();
    let mut code = wasm::CodeSection::new();
    let mut spec = vec![];
    let mut calls = vec![];
    let mut count = vec![];
    (program.0.len() as u32).encode(&mut count);
    let public = Symbols::WASM_SYM_EXPORTED | Symbols::WASM_SYM_NO_STRIP;
    for (i, f) in program.0.iter().enumerate() {
        spec_entry(&mut spec, f);
        let index = HOST.len() as u32 + i as u32;
        symbols.function(public, index, Some(&f.name));
        let signature = arities.iter().position(|n| *n == f.args.len()).unwrap();
        functions.function(signature as u32);
        exports.export(&f.name, wasm::ExportKind::Func, index);
        let body = Body::lower(f);
        code.function(&body.func);
        let start = count.len() + code.byte_len() - body.func.byte_len();
        for (offset, symbol) in body.calls {
            calls.push((start as u32 + offset, symbol));
        }
    }
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&exports)
        .section(&code);
    module.section(wasm::LinkingSection::new().symbol_table(&symbols));
    // Section index 4 (code), followed by the function-index relocation vector.
    let mut reloc = vec![4];
    (calls.len() as u32).encode(&mut reloc);
    for (at, symbol) in calls {
        reloc.push(0);
        at.encode(&mut reloc);
        symbol.encode(&mut reloc);
    }
    custom(&mut module, "reloc.CODE", &reloc);
    custom(&mut module, "contractspecv0", &spec);
    // SCEnvMetaEntry::InterfaceVersion { protocol: 26, pre_release: 0 }
    custom(
        &mut module,
        "contractenvmetav0",
        &[0, 0, 0, 0, 0, 0, 0, 26, 0, 0, 0, 0],
    );
    module.finish()
}
