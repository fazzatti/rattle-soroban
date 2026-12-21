//! Direct Soroban Wasm emission. Methods are a small structured instruction
//! language over typed helper calls. Each distinct primitive is emitted once.
//! This also gives replay a canonical encoding for host and numeric adapters.
mod adapters;
mod integers;
mod lift;
mod products;
mod records;
mod words;

use super::*;
use wasm_encoder::{self as w, BlockType as Block, Instruction as I, ValType::I64};

#[derive(Default)]
struct Pool {
    hosts: Vec<&'static str>,
    data: Vec<u8>,
    scratch: std::ops::Range<usize>,
    offsets: BTreeMap<Vec<u8>, usize>,
}

struct Body<'a> {
    imports: &'a mut Pool,
    layout: &'a mut Layout,
    defs: &'a Defs,
    code: Adapter,
    next: u32,
    optional: bool,
    probe: bool,
}

// Host indices are stable as we collect imports. Calls between adapters
// are relative to the end of that import table until its size is known.
#[derive(Default)]
struct Adapter {
    locals: u32,
    ops: Vec<I<'static>>,
    checks: Vec<(usize, u32)>,
}

impl Adapter {
    fn finish(mut self, imports: u32) -> w::Function {
        for (position, index) in self.checks {
            self.ops[position] = I::Call(imports + index);
        }
        let mut f = w::Function::new_with_locals_types(vec![I64; self.locals as usize]);
        let mut ops = self.ops.into_iter().peekable();
        while let Some(op) = ops.next() {
            let op = match op {
                I::LocalSet(id)
                    if ops
                        .next_if(|next| matches!(next, I::LocalGet(n) if *n == id))
                        .is_some() =>
                {
                    I::LocalTee(id)
                }
                other => other,
            };
            f.instruction(&op);
        }
        f.instruction(&I::End);
        f
    }
}

impl Body<'_> {
    fn ops(&mut self, ops: &[I<'static>]) {
        self.code.ops.extend_from_slice(ops)
    }
    fn temp(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }
    fn host(&mut self, name: &str) {
        let pool = &mut self.imports.hosts;
        let id = pool.iter().position(|h| *h == name).unwrap_or_else(|| {
            pool.push(host::get(name).unwrap().0);
            pool.len() - 1
        });
        self.ops(&[I::Call(id as u32)]);
    }
    fn trap_if(&mut self) {
        self.ops(&[I::If(Block::Empty)]);
        if self.probe {
            self.ops(&[I::I64Const(0), I::Return]);
        } else if self.optional {
            self.ops(&[I::I64Const(2), I::Return]);
        } else {
            self.ops(&[I::Unreachable]);
        }
        self.ops(&[I::End]);
    }
    fn check_member(&mut self, ty: &Ty) {
        // Each shape is emitted once, including recursive optional fields.
        if self.probe {
            self.helper(&Call {
                op: Op::Accepts(ty.clone()),
                args: vec![Ty::Val],
                ret: Ty::Bool,
            });
            self.ops(&[I::I64Eqz]);
            self.trap_if();
            return;
        }
        let check = Call {
            op: Op::Check,
            args: vec![ty.clone()],
            ret: ty.clone(),
        };
        self.helper(&check);
    }

    fn helper(&mut self, call: &Call) {
        self.invoke(Helper::Typed(call.clone()));
    }

    fn invoke(&mut self, helper: Helper) {
        let id = self.layout.intern(helper);
        self.code.checks.push((self.code.ops.len(), id));
        self.ops(&[I::Call(id)]);
    }
}

/// Only typed calls are reachable from contract methods. Bit-level ABI
/// helpers live inside canonical adapters and never appear in proof IR.
#[derive(Clone, PartialEq)]
enum Helper {
    Typed(Call),
    Word(Ty, usize),
    Pack(Ty),
    Vector(usize),
}

impl Helper {
    fn argc(&self) -> usize {
        match self {
            Self::Typed(c) => c.args.len(),
            Self::Word(..) => 1,
            Self::Vector(n) => *n,
            Self::Pack(ty) => (ty.integer().unwrap().0 / 64) as usize,
        }
    }
}

struct Layout {
    helpers: Vec<Helper>,
    imports: u32,
}

impl Layout {
    fn intern(&mut self, c: Helper) -> u32 {
        if let Some(id) = self.helpers.iter().position(|h| h == &c) {
            id as u32
        } else {
            self.helpers.push(c);
            self.helpers.len() as u32 - 1
        }
    }

    fn collect(&mut self, code: &Code) {
        for step in code {
            match step {
                Step::Call(c) => {
                    self.intern(Helper::Typed(c.clone()));
                }
                Step::If(a, b) | Step::While(a, b) => {
                    self.collect(a);
                    self.collect(b)
                }
                _ => {}
            }
        }
    }

    fn method(&self, index: usize) -> u32 {
        self.imports + self.helpers.len() as u32 + index as u32
    }

    fn lower(&self, program: &Program, body: &mut w::Function, code: &Code) -> Res<()> {
        let mut steps = code.iter().peekable();
        while let Some(step) = steps.next() {
            let op = match step {
                Step::Get(id) => I::LocalGet(*id),
                Step::Set(id)
                    if steps
                        .next_if(|next| matches!(next, Step::Get(n) if n == id))
                        .is_some() =>
                {
                    I::LocalTee(*id)
                }
                Step::Set(id) => I::LocalSet(*id),
                Step::Drop => I::Drop,
                Step::Return => I::Return,
                Step::Call(c) => I::Call(
                    self.imports
                        + self
                            .helpers
                            .iter()
                            .position(|h| matches!(h,Helper::Typed(item) if item==c))
                            .unwrap() as u32,
                ),
                Step::Invoke(name) => I::Call(
                    self.method(
                        program
                            .methods
                            .iter()
                            .position(|m| &m.name == name)
                            .unwrap(),
                    ),
                ),
                Step::If(yes, no) => {
                    body.instruction(&I::I32WrapI64)
                        .instruction(&I::If(Block::Result(I64)));
                    self.lower(program, body, yes)?;
                    body.instruction(&I::Else);
                    self.lower(program, body, no)?;
                    I::End
                }
                Step::While(test, inner) => {
                    body.instruction(&I::Block(Block::Empty))
                        .instruction(&I::Loop(Block::Empty));
                    self.lower(program, body, test)?;
                    body.instruction(&I::I64Eqz).instruction(&I::BrIf(1));
                    self.lower(program, body, inner)?;
                    body.instruction(&I::Drop)
                        .instruction(&I::Br(0))
                        .instruction(&I::End)
                        .instruction(&I::End);
                    I::I64Const(2)
                }
                _ => return Err("cannot execute a specification at runtime".into()),
            };
            body.instruction(&op);
        }
        Ok(())
    }
}

fn encode(program: &Program) -> Res<(Vec<u8>, Layout)> {
    let mut layout = Layout {
        helpers: vec![],
        imports: 0,
    };
    for f in &program.methods {
        layout.collect(&f.code)
    }
    let mut pool = Pool::default();
    let mut bodies = w::CodeSection::new();
    let mut adapters = Vec::new();
    while let Some(c) = layout.helpers.get(adapters.len()).cloned() {
        let argc = c.argc() as u32;
        let mut body = Body {
            imports: &mut pool,
            layout: &mut layout,
            defs: &program.defs,
            code: Adapter::default(),
            next: argc,
            probe: false,
            optional: false,
        };
        match &c {
            Helper::Typed(call) => {
                body.probe = matches!(call.op, Op::Accepts(_));
                body.optional = matches!(
                    call.op,
                    Op::Optional(Optional::Arithmetic(_) | Optional::Narrow(_))
                );
                body.adapter(call);
            }
            Helper::Word(ty, part) => body.unpack_word(ty, *part),
            Helper::Pack(ty) => body.pack_words(ty),
            Helper::Vector(n) => body.new_vector(*n),
        }
        body.code.locals = body.next - argc;
        adapters.push(body.code);
    }
    layout.imports = pool.hosts.len() as u32;
    for adapter in adapters {
        bodies.function(&adapter.finish(layout.imports));
    }
    let mut types = w::TypeSection::new();
    let mut signatures = BTreeMap::new();
    let mut signature = |n: usize| {
        *signatures.entry(n).or_insert_with(|| {
            let id = types.len();
            types.ty().function(vec![I64; n], [I64]);
            id
        })
    };
    let mut imports = w::ImportSection::new();
    for id in pool.hosts {
        let (_, module, field, args, _) = host::get(id).unwrap();
        imports.import(
            module,
            field,
            w::EntityType::Function(signature(args.len())),
        );
    }
    let mut fns = w::FunctionSection::new();
    for c in &layout.helpers {
        fns.function(signature(c.argc()));
    }
    let mut exports = w::ExportSection::new();
    for (i, f) in program.methods.iter().enumerate() {
        let sig = &program.defs.functions[&f.name];
        let argc = sig.args.len();
        if sig.public {
            exports.export(&f.name, w::ExportKind::Func, layout.method(i));
        }
        fns.function(signature(argc));
        let mut func = w::Function::new_with_locals_types(vec![I64; f.locals.len() - argc]);
        layout.lower(program, &mut func, &f.code)?;
        func.instruction(&I::End);
        bodies.function(&func);
    }
    let mut memory = w::MemorySection::new();
    memory.memory(w::MemoryType {
        minimum: (pool.data.len() as u64).div_ceil(65536).max(1),
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    exports.export("memory", w::ExportKind::Memory, 0);
    let mut module = w::Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&fns)
        .section(&memory)
        .section(&exports)
        .section(&bodies);
    // Wasm initializes linear memory to zero. Leave trailing padding and
    // reusable scratch space out of the serialized data segment.
    if let Some(last) = pool.data.iter().rposition(|b| *b != 0) {
        pool.data.truncate(last + 1);
        let mut data = w::DataSection::new();
        data.active(0, &w::ConstExpr::i32_const(0), pool.data);
        module.section(&data);
    }
    module.section(&w::CustomSection {
        name: "contractspecv0".into(),
        data: abi::encode(program).into(),
    });
    if !program.defs.metadata.is_empty() {
        module.section(&w::CustomSection {
            name: "contractmetav0".into(),
            data: abi::metadata(&program.defs).into(),
        });
    }
    use soroban_env_common::meta;
    module.section(&w::CustomSection {
        name: meta::ENV_META_V0_SECTION_NAME.into(),
        data: meta::XDR.as_slice().into(),
    });
    let bytes = module.finish();
    wasmparser::Validator::new()
        .validate_all(&bytes)
        .map_err(|e| format!("invalid generated Wasm: {e}"))?;
    Ok((bytes, layout))
}

pub(super) fn emit(program: &Program) -> Res<Vec<u8>> {
    Ok(encode(program)?.0)
}

pub(super) use lift::decode;

#[cfg(test)]
#[path = "../../../tests/internal/lowering.rs"]
mod lowering_tests;
