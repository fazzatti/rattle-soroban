//! Instruction-level semantics for closed and explicitly scripted kernels.
//! No access to the compiler IR, helper table, symbolic executor or prover.
//! Unsupported instructions, imports and loops without a proven finite
//! unrolling fail the proof. A symbolic back edge must be the loop tail.
use super::{u32v, word};
use std::collections::BTreeMap;
use wasmparser::{
    BlockType, ExternalKind, FunctionBody, Operator as Op, Parser, Payload, ValType, Validator,
};
use z3::ast::{Array, Ast, Bool, BV};

struct Conditional {
    test: Bool,
    // The comparison of two full-width limbs returns an i32 condition.
    // Even on a terminated path the placeholder must match the other arm.
    result: Option<u32>,
    depth: usize,
    before: Vec<BV>,
    otherwise: Bool,
    then: Option<(Option<BV>, Vec<BV>, Bool)>,
}

enum Control<'a> {
    If(Conditional),
    Block {
        height: usize,
        result: bool,
        exits: Vec<(Bool, Option<BV>, Vec<BV>)>,
    },
    Loop {
        restart: Box<wasmparser::OperatorsReader<'a>>,
        height: usize,
        exits: Vec<(Bool, Vec<BV>)>,
    },
}

pub struct Module<'a> {
    initial: Array,
    globals: Vec<i64>,
    mutable_words: usize,
    imports: Vec<usize>,
    map_unpack: Option<usize>,
    vec_unpack: Option<usize>,
    unpack_pairs: BTreeMap<usize, (usize, [BV; 2])>,
    functions: Vec<(usize, FunctionBody<'a>)>,
    exports: BTreeMap<&'a str, usize>,
}

pub struct Reply {
    pub import: usize,
    pub word: BV,
    pub trap: Bool,
}

pub struct Event {
    pub enabled: Bool,
    pub args: Vec<BV>,
    pub memory: Array,
}

impl Event {
    // Decode a word as the host observes it at this call, independently
    // of how many stores were used to construct its byte representation.
    pub fn word_at(&self, start: u64) -> BV {
        load_word(&self.memory, &u32v(start.try_into().unwrap()))
    }
}

pub fn empty_memory() -> Array {
    Array::const_array(&z3::Sort::bitvector(32), &BV::from_u64(0, 8))
}

fn load_word(memory: &Array, start: &BV) -> BV {
    (0..8)
        .rev()
        .map(|i| memory.select(&start.bvadd(u32v(i))).as_bv().unwrap())
        .reduce(|hi, lo| hi.concat(&lo))
        .unwrap()
        .simplify()
}

fn store_word(memory: &mut Array, start: &BV, value: &BV, enabled: &Bool) {
    assert_eq!(value.get_size(), 64);
    for i in 0..8 {
        let at = start.bvadd(u32v(i)).simplify();
        let old = memory.select(&at).as_bv().unwrap().simplify();
        let byte = enabled.ite(&value.extract(i * 8 + 7, i * 8), &old);
        *memory = memory.store(&at, &byte);
    }
}

// A modeled kernel has exactly one 64 KiB page. Check the effective
// address without wrapping either addition. The copy takes a snapshot
// of the source even for overlapping ranges.
fn access(live: &mut Bool, trap: &mut Bool, valid: Bool) {
    let valid = valid.simplify();
    *trap = Bool::or(&[trap.clone(), Bool::and(&[live.clone(), valid.not()])]);
    *live = Bool::and(&[live.clone(), valid]);
}

struct Script<'a> {
    replies: &'a [Reply],
    events: Vec<Event>,
    memory: Array,
    registers: Vec<BV>,
    too_long: Vec<Bool>,
    // Optional post-state of one successful SDK copy into guest memory.
    // The caller separately checks the range, arguments and liveness.
    host_copy: Option<(usize, &'a [BV])>,
}

pub struct Outcome {
    pub word: BV,
    pub trap: Bool,
}

pub fn flag(test: Bool, width: u32) -> BV {
    test.ite(&BV::from_u64(1, width), &BV::from_u64(0, width))
}

// Repeated additions with a zero low half do not require a chain of
// 64-bit carry formulas. Check the premise on the operand itself (no
// assumptions about the kernel, word tags or which path is active).
fn aligned_sum(a: &BV, b: &BV) -> BV {
    a.extract(63, 32)
        .bvadd(b.extract(63, 32))
        .concat(a.extract(31, 0))
}

#[test]
fn a_zero_low_half_cannot_carry_into_the_high_sum() {
    let a = BV::new_const("addend", 64);
    let b = BV::new_const("multiple", 64);
    super::unsat(
        "i64.add with any multiple of 2^32",
        Bool::and(&[
            b.extract(31, 0).eq(u32v(0)),
            aligned_sum(&a, &b).ne(a.bvadd(&b)),
        ]),
    );
}

fn pop(stack: &mut Vec<BV>) -> BV {
    stack.pop().unwrap()
}

impl<'a> Module<'a> {
    pub fn parse(bytes: &'a [u8]) -> Self {
        Self::with_imports(bytes, &[])
    }

    pub fn with_imports(bytes: &'a [u8], expected: &[(&str, &str, usize)]) -> Self {
        Self::layout(bytes, expected, 0, 1)
    }

    // A memory-optimized pure adapter needs no memory page at entry.
    pub fn scalar(bytes: &'a [u8]) -> Self {
        let module = Self::layout(bytes, &[], 0, 0);
        module.no_memory_access();
        module
    }

    // Scalar SDK integer adapters can import arithmetic while keeping
    // both the mutable global prefix and initial page count at zero.
    // Pin the one numeric import and reject any data or memory access.
    pub fn scalar_integer(bytes: &'a [u8], field: &str) -> Self {
        let module = Self::layout(bytes, &[("i", field, 2)], 0, 0);
        module.no_memory_access();
        module
    }

    // This mode pins a zero-page module with an exact, private prefix
    // of mutable i64 globals. It admits only direct external calls, no
    // memory operators, active data or host copies into guest memory.
    pub fn registers(bytes: &'a [u8], expected: &[(&str, &str, usize)], n: usize) -> Self {
        assert!(n > 0);
        assert!(expected.iter().all(|i| matches!(i, ("d", "_" | "0", 3))));
        let module = Self::layout(bytes, expected, n, 0);
        module.no_memory_access();
        module
    }

    fn layout(
        bytes: &'a [u8],
        expected: &[(&str, &str, usize)],
        mutable_words: usize,
        pages: u64,
    ) -> Self {
        Validator::new().validate_all(bytes).unwrap();
        let mut initial = empty_memory();
        let mut globals = vec![];
        let mut has_memory = false;
        let mut imports = vec![];
        let mut types = Vec::new();
        let mut arities = Vec::new();
        let mut functions = Vec::new();
        let mut exports = BTreeMap::new();
        for item in Parser::new(0).parse_all(bytes) {
            match item.unwrap() {
                Payload::TypeSection(reader) => {
                    for ty in reader.into_iter_err_on_gc_types() {
                        let ty = ty.unwrap();
                        assert!(ty.params().iter().all(|t| *t == ValType::I64));
                        assert_eq!(ty.results(), &[ValType::I64]);
                        types.push(ty.params().len());
                    }
                }
                Payload::ImportSection(reader) => {
                    for entry in reader {
                        let entry = entry.unwrap();
                        let wasmparser::TypeRef::Func(index) = entry.ty else {
                            panic!("non-function import")
                        };
                        let arity = types[index as usize];
                        assert_eq!(
                            expected.get(imports.len()),
                            Some(&(entry.module, entry.name, arity)),
                            "unexpected Wasm import"
                        );
                        imports.push(arity);
                    }
                }
                Payload::FunctionSection(reader) => {
                    for id in reader {
                        arities.push(types[id.unwrap() as usize]);
                    }
                }
                Payload::GlobalSection(reader) => {
                    // All imports are functions. The global index space
                    // therefore consists solely of these declared words.
                    for global in reader {
                        let global = global.unwrap();
                        let ty = global.ty;
                        assert!(ty.content_type == ValType::I64 && !ty.shared);
                        assert_eq!(ty.mutable, globals.len() < mutable_words);
                        let mut init = global.init_expr.get_operators_reader();
                        let Op::I64Const { value } = init.read().unwrap() else {
                            panic!("expected an i64 constant initializer")
                        };
                        assert!(matches!(init.read(), Ok(Op::End)) && init.eof());
                        if ty.mutable {
                            assert_eq!(value, 0);
                        }
                        globals.push(value);
                    }
                }
                Payload::ExportSection(reader) => {
                    for export in reader {
                        let export = export.unwrap();
                        assert_ne!(export.kind, ExternalKind::Global);
                        if export.kind == ExternalKind::Func {
                            exports.insert(export.name, export.index as usize);
                        }
                    }
                }
                Payload::CodeSectionEntry(f) => functions.push((arities[functions.len()], f)),
                Payload::CodeSectionStart { count, .. } => {
                    assert_eq!(count as usize, arities.len())
                }
                Payload::MemorySection(reader) => {
                    has_memory = true;
                    assert_eq!(reader.count(), 1);
                    let mem = reader.into_iter().next().unwrap().unwrap();
                    assert!(
                        !mem.memory64
                            && !mem.shared
                            && mem.initial == pages
                            && mem.page_size_log2.is_none()
                    );
                }
                Payload::DataSection(reader) => {
                    assert_eq!(pages, 1);
                    assert_eq!(mutable_words, 0);
                    // Active segments are copied in section order before
                    // any export runs. Do not assume zero-filled memory
                    // when a contract contains record keys or literal data.
                    for item in reader {
                        let data = item.unwrap();
                        let wasmparser::DataKind::Active {
                            memory_index: 0,
                            offset_expr,
                        } = data.kind
                        else {
                            panic!("unsupported data segment");
                        };
                        let mut offset = offset_expr.get_operators_reader();
                        let Op::I32Const { value } = offset.read().unwrap() else {
                            panic!("expected a constant data offset");
                        };
                        assert!(matches!(offset.read(), Ok(Op::End)) && offset.eof());
                        let start = u32::try_from(value).unwrap();
                        assert!(start as usize + data.data.len() <= 65_536);
                        for (i, byte) in data.data.iter().enumerate() {
                            initial = initial
                                .store(&u32v(start + i as u32), &BV::from_u64((*byte).into(), 8));
                        }
                    }
                }
                Payload::Version { .. } | Payload::CustomSection(_) | Payload::End(_) => {}
                other => panic!("unmodeled Wasm section {other:?}"),
            }
        }
        assert_eq!(imports.len(), expected.len());
        assert!(globals.len() >= mutable_words);
        assert!(pages == 1 || has_memory);
        Self {
            initial,
            globals,
            mutable_words,
            imports,
            map_unpack: expected.iter().position(|entry| *entry == ("m", "c", 4)),
            vec_unpack: expected.iter().position(|entry| *entry == ("v", "h", 3)),
            unpack_pairs: BTreeMap::new(),
            functions,
            exports,
        }
    }

    // The host ABI probes forward raw addresses. A host can read or
    // overwrite the buffers, but no guest instruction may observe memory.
    // Only in this mode does unpack have no observable memory effect.
    // Other probes must still provide every explicit map or vector field.
    pub fn forwarding(bytes: &'a [u8], expected: &[(&str, &str, usize)]) -> Self {
        let mut module = Self::with_imports(bytes, expected);
        module.no_memory_access();
        module.map_unpack = None;
        module.vec_unpack = None;
        module
    }

    fn no_memory_access(&self) {
        for (_, body) in &self.functions {
            for op in body.get_operators_reader().unwrap() {
                assert!(
                    !matches!(
                        op.unwrap(),
                        Op::I64Load8U { .. }
                            | Op::I64Load16U { .. }
                            | Op::I64Load32U { .. }
                            | Op::I64Load32S { .. }
                            | Op::I32Load { .. }
                            | Op::I32Load8U { .. }
                            | Op::I32Load16U { .. }
                            | Op::I32Store { .. }
                            | Op::I32Store8 { .. }
                            | Op::I64Store16 { .. }
                            | Op::I64Store32 { .. }
                            | Op::MemoryGrow { .. }
                            | Op::MemorySize { .. }
                            | Op::I64Load { .. }
                            | Op::I64Store { .. }
                            | Op::I64Store8 { .. }
                            | Op::MemoryCopy { .. }
                    ),
                    "this proof requires a module without guest memory accesses"
                );
            }
        }
    }

    pub fn run(&self, name: &str, args: &[BV]) -> Outcome {
        self.scripted(name, args, &[]).0
    }

    // Two raw Val words from a successful map_unpack_to_linear_memory.
    // The trace separately proves the key descriptors and the live requests.
    pub fn map_pair(&mut self, call: usize, fields: [BV; 2]) {
        let import = self.map_unpack.unwrap();
        assert!(self.unpack_pairs.insert(call, (import, fields)).is_none());
    }

    pub fn vector_pair(&mut self, call: usize, fields: [BV; 2]) {
        let import = self.vec_unpack.unwrap();
        assert!(self.unpack_pairs.insert(call, (import, fields)).is_none());
    }

    pub fn scripted(&self, name: &str, args: &[BV], replies: &[Reply]) -> (Outcome, Vec<Event>) {
        for (&call, (import, _)) in &self.unpack_pairs {
            assert_eq!(replies[call].import, *import);
        }
        let mut script = Script {
            replies,
            events: vec![],
            memory: self.initial.clone(),
            registers: vec![word(0); self.mutable_words],
            too_long: vec![],
            host_copy: None,
        };
        let result = self.evaluate(
            self.exports[name] - self.imports.len(),
            args.to_vec(),
            0,
            Bool::from_bool(true),
            &mut script,
        );
        assert_eq!(script.events.len(), replies.len(), "unused host replies");
        if !script.too_long.is_empty() {
            let test = Bool::or(&script.too_long).simplify();
            assert_eq!(
                super::solver_for(test).check(),
                z3::SatResult::Unsat,
                "unproven memory.copy expansion bound"
            );
        }
        (result, script.events)
    }

    fn evaluate(
        &self,
        id: usize,
        mut locals: Vec<BV>,
        depth: usize,
        mut live: Bool,
        script: &mut Script<'_>,
    ) -> Outcome {
        assert!(depth < self.functions.len(), "recursive compiler kernel");
        let (arity, body) = &self.functions[id];
        assert_eq!(*arity, locals.len());
        for decl in body.get_locals_reader().unwrap() {
            let (count, ty) = decl.unwrap();
            assert_eq!(ty, ValType::I64);
            locals.extend((0..count).map(|_| BV::from_u64(0, 64)));
        }
        let mut stack: Vec<BV> = Vec::new();
        let mut input = body.get_operators_reader().unwrap();
        let mut trap = Bool::from_bool(false);
        let mut early = Vec::new();
        let mut control = Vec::new();
        let mut steps = 0;
        loop {
            steps += 1;
            assert!(steps <= 16_384, "instruction limit exceeded");
            let op = input.read().unwrap();
            let value = match op {
                // A compact identity adapter may leave a no-op marker.
                // It must preserve the entire stack and all live paths.
                Op::Nop => continue,
                Op::Block { blockty }
                    if matches!(blockty, BlockType::Empty | BlockType::Type(ValType::I64)) =>
                {
                    control.push(Control::Block {
                        height: stack.len(),
                        result: blockty != BlockType::Empty,
                        exits: vec![],
                    });
                    continue;
                }
                Op::If { blockty } => {
                    let test = pop(&mut stack).ne(BV::from_u64(0, 32));
                    let otherwise = Bool::and(&[live.clone(), test.not()]);
                    live = Bool::and(&[live, test.clone()]);
                    control.push(Control::If(Conditional {
                        test,
                        result: match blockty {
                            BlockType::Empty => None,
                            BlockType::Type(ValType::I64) => Some(64),
                            BlockType::Type(ValType::I32) => Some(32),
                            other => panic!("unsupported if result {other:?}"),
                        },
                        depth: stack.len(),
                        before: locals.clone(),
                        otherwise,
                        then: None,
                    }));
                    continue;
                }
                Op::Else => {
                    let Some(Control::If(choice)) = control.last_mut() else {
                        panic!("unexpected else")
                    };
                    let yes = choice.result.map(|width| {
                        let value = pop(&mut stack);
                        assert_eq!(value.get_size(), width);
                        value
                    });
                    assert_eq!(choice.depth, stack.len());
                    choice.then = Some((yes, locals, live));
                    locals = std::mem::take(&mut choice.before);
                    live = choice.otherwise.clone();
                    continue;
                }
                Op::Loop {
                    blockty: BlockType::Empty,
                } => {
                    control.push(Control::Loop {
                        restart: Box::new(input.clone()),
                        height: stack.len(),
                        exits: vec![],
                    });
                    continue;
                }
                // The compact counted loop evaluates a guard inside a
                // loop and branches back from the end of its then arm.
                // Save the false arm at the point of the guard, before
                // any updates. Memory and trap effects already carry
                // their own activation conditions.
                Op::Br { relative_depth: 1 }
                    if matches!(
                        control.as_slice(),
                        [.., Control::Loop { .. }, Control::If(_)]
                    ) =>
                {
                    let mut tail = input.clone();
                    assert!(matches!(tail.read().unwrap(), Op::End));
                    assert!(matches!(tail.read().unwrap(), Op::End));
                    let Some(Control::If(choice)) = control.last() else {
                        unreachable!()
                    };
                    assert!(choice.result.is_none() && choice.then.is_none());
                    assert_eq!(stack.len(), choice.depth);
                    // No live execution takes the back edge. Let the
                    // ordinary ends merge the last false arm and all
                    // earlier exits. A dead body cannot cause a retry.
                    if live.simplify().as_bool() == Some(false) {
                        continue;
                    }
                    let Some(Control::If(choice)) = control.pop() else {
                        unreachable!()
                    };
                    let Some(Control::Loop {
                        restart,
                        height,
                        exits,
                    }) = control.last_mut()
                    else {
                        unreachable!()
                    };
                    assert_eq!(stack.len(), *height);
                    assert!(exits.len() < 64, "unresolved symbolic loop bound");
                    exits.push((choice.otherwise, choice.before));
                    input = (**restart).clone();
                    continue;
                }
                Op::BrIf { relative_depth: 0 }
                    if matches!(control.last(), Some(Control::Loop { .. })) =>
                {
                    let Some(Control::Loop {
                        restart,
                        height,
                        exits,
                    }) = control.last_mut()
                    else {
                        panic!("unexpected branch")
                    };
                    let repeat = pop(&mut stack).ne(BV::from_u64(0, 32)).simplify();
                    assert_eq!(stack.len(), *height);
                    match repeat.as_bool() {
                        Some(false) => {}
                        Some(true) => input = (**restart).clone(),
                        None => {
                            // Split the terminating executions off at the
                            // back edge. Even if all known paths exit, the
                            // guard must simplify to false before the cap.
                            assert!(matches!(input.clone().read().unwrap(), Op::End));
                            assert!(exits.len() < 64, "unresolved symbolic loop bound");
                            exits.push((Bool::and(&[live.clone(), repeat.not()]), locals.clone()));
                            live = Bool::and(&[live, repeat]).simplify();
                            input = (**restart).clone();
                        }
                    }
                    continue;
                }
                Op::BrIf { relative_depth } if relative_depth as usize == control.len() => {
                    // The implicit outer label returns the top i64. The
                    // fallthrough path keeps that exact operand in place.
                    let take = pop(&mut stack).ne(BV::from_u64(0, 32));
                    let value = stack.last().unwrap().clone();
                    assert_eq!(value.get_size(), 64);
                    early.push((Bool::and(&[live.clone(), take.clone()]), value));
                    live = Bool::and(&[live, take.not()]).simplify();
                    continue;
                }
                Op::BrIf { relative_depth } => {
                    let target = control.len() - 1 - relative_depth as usize;
                    let Control::Block {
                        height,
                        result: false,
                        exits,
                    } = &mut control[target]
                    else {
                        panic!("only a valueless block can consume this conditional exit")
                    };
                    let take = pop(&mut stack).ne(BV::from_u64(0, 32));
                    assert!(*height <= stack.len());
                    exits.push((
                        Bool::and(&[live.clone(), take.clone()]),
                        None,
                        locals.clone(),
                    ));
                    live = Bool::and(&[live, take.not()]).simplify();
                    continue;
                }
                Op::End => match control.pop() {
                    None => break,
                    Some(Control::Loop { height, exits, .. }) => {
                        assert_eq!(stack.len(), height);
                        for (guard, saved) in exits {
                            for (slot, old) in locals.iter_mut().zip(saved) {
                                if *slot != old {
                                    *slot = guard.ite(&old, &*slot);
                                }
                            }
                            live = Bool::or(&[live, guard]).simplify();
                        }
                        continue;
                    }
                    Some(Control::Block {
                        height,
                        result,
                        exits,
                    }) => {
                        let mut val = result.then(|| pop(&mut stack));
                        assert_eq!(stack.len(), height);
                        for (guard, word, saved) in exits {
                            if let Some(v) = &mut val {
                                *v = guard.ite(&word.unwrap(), &*v);
                            }
                            for (slot, old) in locals.iter_mut().zip(saved) {
                                if *slot != old {
                                    *slot = guard.ite(&old, &*slot);
                                }
                            }
                            live = Bool::or(&[guard, live]).simplify();
                        }
                        let Some(val) = val else { continue };
                        val
                    }
                    Some(Control::If(choice)) => {
                        let (yes, fields, yes_live) = choice.then.unwrap_or_else(|| {
                            assert!(choice.result.is_none());
                            let fields = std::mem::replace(&mut locals, choice.before);
                            (None, fields, std::mem::replace(&mut live, choice.otherwise))
                        });
                        let no = choice.result.map(|width| {
                            let value = pop(&mut stack);
                            assert_eq!(value.get_size(), width);
                            value
                        });
                        assert_eq!(choice.depth, stack.len());
                        for (slot, y) in locals.iter_mut().zip(fields) {
                            if *slot != y {
                                *slot = choice.test.ite(&y, &*slot);
                            }
                        }
                        live = Bool::or(&[yes_live, live]).simplify();
                        if choice.result.is_none() {
                            continue;
                        }
                        choice.test.ite(&yes.unwrap(), &no.unwrap())
                    }
                },
                Op::Drop => {
                    pop(&mut stack);
                    continue;
                }
                Op::Return | Op::Br { .. } | Op::Unreachable => {
                    // A transfer makes the remainder of this arm unreachable.
                    // The emitter may still have a drop and unit initializer
                    // after a semicolon. Advance to the matching delimiter
                    // without interpreting a single effect on that path.
                    let mut nested = 0;
                    loop {
                        let mut next = input.clone();
                        match next.read().unwrap() {
                            Op::Else | Op::End if nested == 0 => break,
                            Op::End => nested -= 1,
                            Op::If { .. } | Op::Loop { .. } | Op::Block { .. } => nested += 1,
                            Op::Nop
                            | Op::Drop
                            | Op::Call { .. }
                            | Op::Else
                            | Op::GlobalGet { .. }
                            | Op::I64Const { .. } => {}
                            other => panic!("unsupported trailing instruction {other:?}"),
                        }
                        input = next;
                    }
                    match op {
                        Op::Br { relative_depth } => {
                            let target = control.len() - 1 - relative_depth as usize;
                            let Control::Block { result, exits, .. } = &mut control[target] else {
                                panic!("unsupported branch label")
                            };
                            exits.push((live, result.then(|| pop(&mut stack)), locals.clone()));
                        }
                        Op::Return => early.push((live, pop(&mut stack))),
                        _ => trap = Bool::or(&[trap, live]),
                    }
                    live = Bool::from_bool(false);
                    let (depth, result) = match control.last() {
                        Some(Control::If(c)) => (c.depth, c.result),
                        Some(Control::Block { height, result, .. }) => {
                            (*height, result.then_some(64))
                        }
                        Some(Control::Loop { height, .. }) => (*height, None),
                        None => (0, Some(64)),
                    };
                    assert!(depth <= stack.len());
                    stack.truncate(depth);
                    if let Some(width) = result {
                        stack.push(BV::from_u64(0, width));
                    }
                    continue;
                }
                Op::I64Const { value } => BV::from_i64(value, 64),
                Op::GlobalGet { global_index } if (global_index as usize) < self.mutable_words => {
                    script.registers[global_index as usize].clone()
                }
                Op::GlobalGet { global_index } => {
                    BV::from_i64(self.globals[global_index as usize], 64)
                }
                Op::GlobalSet { global_index } => {
                    // A call and its caller share the same instance. Like a
                    // store, a write is visible only along its live path.
                    let slot = &mut script.registers[global_index as usize];
                    *slot = live.ite(&pop(&mut stack), &*slot);
                    continue;
                }
                Op::I32Const { value } => BV::from_i64(value.into(), 32),
                Op::LocalGet { local_index } => locals[local_index as usize].clone(),
                Op::LocalSet { local_index } => {
                    locals[local_index as usize] = pop(&mut stack);
                    continue;
                }
                Op::LocalTee { local_index } => {
                    locals[local_index as usize] = stack.last().unwrap().clone();
                    continue;
                }
                Op::I64Load8U { memarg } | Op::I64Store8 { memarg } => {
                    let value = matches!(op, Op::I64Store8 { .. }).then(|| pop(&mut stack));
                    let addr = pop(&mut stack);
                    assert_eq!(memarg.memory, 0);
                    // Check the full effective address before truncating it.
                    // A disabled store cannot alter the following host snapshot.
                    let effective = addr.zero_ext(32).bvadd(BV::from_u64(memarg.offset, 64));
                    access(
                        &mut live,
                        &mut trap,
                        effective.bvult(BV::from_u64(65536, 64)),
                    );
                    let at = effective.extract(31, 0).simplify();
                    if let Some(value) = value {
                        let old = script.memory.select(&at).as_bv().unwrap();
                        let byte = live.ite(&value.extract(7, 0), &old);
                        script.memory = script.memory.store(&at, &byte);
                        continue;
                    }
                    script
                        .memory
                        .select(&at)
                        .as_bv()
                        .unwrap()
                        .zero_ext(56)
                        .simplify()
                }
                Op::I64Store { memarg } | Op::I64Load { memarg } => {
                    let value = matches!(op, Op::I64Store { .. }).then(|| pop(&mut stack));
                    let addr = pop(&mut stack);
                    assert_eq!(memarg.memory, 0);
                    let offset = u32::try_from(memarg.offset).unwrap();
                    assert!(offset <= 65536 - 8);
                    access(&mut live, &mut trap, addr.bvule(u32v(65536 - 8 - offset)));
                    let start = addr.bvadd(u32v(offset)).simplify();
                    if let Some(value) = value {
                        store_word(&mut script.memory, &start, &value, &live);
                        continue;
                    }
                    load_word(&script.memory, &start)
                }
                Op::MemoryCopy {
                    src_mem: 0,
                    dst_mem: 0,
                } => {
                    let size = pop(&mut stack).simplify();
                    let src = pop(&mut stack).simplify();
                    let dst = pop(&mut stack).simplify();
                    let enough = |at: &BV| {
                        at.zero_ext(1)
                            .bvadd(size.zero_ext(1))
                            .bvule(BV::from_u64(65536, 33))
                    };
                    access(
                        &mut live,
                        &mut trap,
                        Bool::and(&[enough(&src), enough(&dst)]),
                    );
                    let bound = match size.as_u64() {
                        Some(n) if n <= 256 => n as usize,
                        _ => {
                            script
                                .too_long
                                .push(Bool::and(&[live.clone(), size.bvugt(u32v(32))]));
                            32
                        }
                    };
                    let mut copied = script.memory.clone();
                    for i in 0..bound as u32 {
                        let from = src.bvadd(u32v(i)).simplify();
                        let to = dst.bvadd(u32v(i)).simplify();
                        let v = script.memory.select(&from).as_bv().unwrap().simplify();
                        let old = script.memory.select(&to).as_bv().unwrap().simplify();
                        let active = Bool::and(&[live.clone(), size.bvugt(u32v(i)).simplify()]);
                        copied = copied.store(&to, &active.ite(&v, &old));
                    }
                    script.memory = copied;
                    continue;
                }
                Op::Call { function_index } => {
                    let target = function_index as usize;
                    let result = if target < self.imports.len() {
                        let args = stack.split_off(stack.len() - self.imports[target]);
                        let reply = &script.replies[script.events.len()];
                        assert_eq!(reply.import, target, "host call order");
                        script.events.push(Event {
                            enabled: live.clone(),
                            memory: script.memory.clone(),
                            args,
                        });
                        if Some(target) == self.map_unpack || Some(target) == self.vec_unpack {
                            let call = script.events.len() - 1;
                            let event = &script.events[call];
                            let (_, values) = &self.unpack_pairs[&call];
                            // Only a static, correctly tagged, in-bounds
                            // two-word destination is supported here.
                            // Both imports end with the destination and count.
                            let dst = event.args.len() - 2;
                            let ptr = event.args[dst].simplify().as_u64().unwrap();
                            assert_eq!(ptr as u32, 4);
                            assert_eq!(event.args[dst + 1].simplify().as_u64(), Some(2 << 32 | 4));
                            let at = (ptr >> 32) as u32;
                            assert!(at <= 65_536 - 16);
                            let copying = Bool::and(&[live.clone(), reply.trap.not()]);
                            for (i, field) in values.iter().enumerate() {
                                store_word(
                                    &mut script.memory,
                                    &u32v(at + i as u32 * 8),
                                    field,
                                    &copying,
                                );
                            }
                        }
                        if let Some((_, bytes)) = script
                            .host_copy
                            .filter(|(i, _)| *i + 1 == script.events.len())
                        {
                            let event = script.events.last().unwrap();
                            let ptr = event.args[2].extract(63, 32).simplify();
                            let count = event.args[3].extract(63, 32).simplify();
                            let copying = Bool::and(&[live.clone(), reply.trap.not()]);
                            assert!(ptr.as_u64().unwrap() + bytes.len() as u64 <= 65536);
                            script.too_long.push(Bool::and(&[
                                copying.clone(),
                                count.bvugt(u32v(bytes.len() as u32)),
                            ]));
                            for (i, byte) in bytes.iter().enumerate() {
                                assert_eq!(byte.get_size(), 8);
                                let at = ptr.bvadd(u32v(i as u32)).simplify();
                                let old = event.memory.select(&at).as_bv().unwrap();
                                let enabled =
                                    Bool::and(&[copying.clone(), count.bvugt(u32v(i as u32))]);
                                script.memory = script.memory.store(&at, &enabled.ite(byte, &old));
                            }
                        }
                        Outcome {
                            word: reply.word.clone(),
                            trap: reply.trap.clone(),
                        }
                    } else {
                        let target = target - self.imports.len();
                        let args = stack.split_off(stack.len() - self.functions[target].0);
                        self.evaluate(target, args, depth + 1, live.clone(), script)
                    };
                    trap = Bool::or(&[trap, Bool::and(&[live.clone(), result.trap.clone()])]);
                    live = Bool::and(&[live, result.trap.not()]);
                    result.word
                }
                Op::Select => {
                    let test = pop(&mut stack).ne(BV::from_u64(0, 32));
                    let no = pop(&mut stack);
                    test.ite(&pop(&mut stack), &no)
                }
                Op::I32WrapI64 => pop(&mut stack).extract(31, 0),
                Op::I64ExtendI32U => pop(&mut stack).zero_ext(32),
                Op::I64ExtendI32S => pop(&mut stack).sign_ext(32),
                Op::I64Eqz => flag(pop(&mut stack).eq(BV::from_u64(0, 64)), 32),
                Op::I32Eqz => flag(pop(&mut stack).eq(BV::from_u64(0, 32)), 32),
                Op::I32Clz | Op::I64Clz | Op::I32Ctz | Op::I32Popcnt => {
                    let x = pop(&mut stack);
                    let width = x.get_size();
                    let constant = |n: u32| BV::from_u64(n.into(), width);
                    let mut n = constant(if matches!(op, Op::I32Popcnt) {
                        0
                    } else {
                        width
                    });
                    for bit in 0..width {
                        let pos = if matches!(op, Op::I32Ctz) {
                            width - 1 - bit
                        } else {
                            bit
                        };
                        let set = x.extract(pos, pos).zero_ext(width - 1);
                        n = match op {
                            Op::I32Popcnt => n.bvadd(set),
                            _ => set.eq(constant(1)).ite(&constant(width - 1 - bit), &n),
                        }
                    }
                    n
                }
                other => {
                    let b = pop(&mut stack);
                    let a = pop(&mut stack);
                    // WebAssembly masks shift counts independently of any
                    // source-language overflow checks the compiler emitted.
                    let count = || {
                        b.as_u64().map_or_else(
                            || b.bvand(BV::from_u64(63, 64)),
                            |n| BV::from_u64(n % 64, 64),
                        )
                    };
                    match other {
                        // Apply the split only to closed kernels. In scripted
                        // kernels each host limb is already an i64, and its
                        // original width matches the carry oracle.
                        Op::I64Add
                            if self.imports.is_empty()
                                && b.extract(31, 0).simplify().as_u64() == Some(0) =>
                        {
                            aligned_sum(&a, &b)
                        }
                        Op::I32Add | Op::I64Add => a.bvadd(&b),
                        Op::I64Sub => a.bvsub(&b),
                        Op::I64Mul => a.bvmul(&b),
                        Op::I64DivU | Op::I64RemU => {
                            access(&mut live, &mut trap, b.ne(word(0)));
                            if matches!(other, Op::I64DivU) {
                                a.bvudiv(b)
                            } else {
                                a.bvurem(b)
                            }
                        }
                        Op::I64DivS | Op::I64RemS => {
                            let overflow = Bool::and(&[
                                Bool::from_bool(matches!(other, Op::I64DivS)),
                                a.eq(BV::from_i64(i64::MIN, 64)),
                                b.eq(BV::from_i64(-1, 64)),
                            ]);
                            let fault = Bool::or(&[overflow, b.eq(BV::from_i64(0, 64))]);
                            trap = Bool::or(&[trap, Bool::and(&[live.clone(), fault.clone()])]);
                            live = Bool::and(&[live, fault.not()]);
                            if matches!(other, Op::I64DivS) {
                                a.bvsdiv(&b)
                            } else {
                                a.bvsrem(&b)
                            }
                        }
                        // Expand rotations as two shifts. The reference
                        // theorem uses the SMT rotation operation directly.
                        Op::I32Rotl | Op::I32Rotr | Op::I64Rotl | Op::I64Rotr => {
                            let width = a.get_size();
                            let bits = BV::from_u64(width.into(), width);
                            let n = b.bvand(BV::from_u64(u64::from(width - 1), width));
                            let rest = bits.bvsub(&n);
                            let (l, r) = if matches!(other, Op::I32Rotl | Op::I64Rotl) {
                                (n, rest)
                            } else {
                                (rest, n)
                            };
                            a.bvshl(l).bvor(a.bvlshr(r))
                        }
                        Op::I64Shl => a.bvshl(count()),
                        Op::I64ShrU => a.bvlshr(count()),
                        Op::I64ShrS => a.bvashr(count()),
                        Op::I32And | Op::I64And => a.bvand(&b),
                        Op::I32Or | Op::I64Or => a.bvor(&b),
                        Op::I64Xor => a.bvxor(&b),
                        Op::I32Eq | Op::I64Eq => flag(a.eq(&b), 32),
                        Op::I32Ne | Op::I64Ne => flag(a.ne(&b), 32),
                        Op::I32LtU | Op::I64LtU => flag(a.bvult(&b), 32),
                        Op::I64LeU => flag(a.bvule(&b), 32),
                        Op::I64GtU => flag(a.bvugt(&b), 32),
                        Op::I64GeU => flag(a.bvuge(&b), 32),
                        Op::I64LtS => flag(a.bvslt(&b), 32),
                        Op::I64GtS => flag(a.bvsgt(&b), 32),
                        Op::I64LeS => flag(a.bvsle(&b), 32),
                        Op::I64GeS => flag(a.bvsge(&b), 32),
                        _ => panic!("unmodeled instruction {other:?}"),
                    }
                }
            };
            stack.push(value);
        }
        assert!(input.eof());
        assert_eq!(stack.len(), 1);
        Outcome {
            // An instruction that traps has no observable output. Keeping
            // the normal expression unguarded here avoids feeding a spurious
            // zero into subsequent computations in the caller.
            word: early
                .into_iter()
                .rev()
                .fold(pop(&mut stack), |rest, (test, word)| test.ite(&word, &rest)),
            trap,
        }
    }
}

// Exercise the evaluator itself against Wasmi. Validator accepts active data
// past the initial page because the bounds check occurs at instantiation.
fn literals(offset: i32) -> Vec<u8> {
    use wasm_encoder as w;
    let mut memory = w::MemorySection::new();
    memory.memory(w::MemoryType {
        minimum: 1,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut exports = w::ExportSection::new();
    exports.export("memory", w::ExportKind::Memory, 0);
    let mut data = w::DataSection::new();
    data.active(0, &w::ConstExpr::i32_const(65_529), [1, 2, 3, 4, 5, 6, 7]);
    data.active(0, &w::ConstExpr::i32_const(offset), [10, 11, 12]);
    let mut module = w::Module::new();
    module.section(&memory).section(&exports).section(&data);
    module.finish()
}

fn initial_word(bytes: &[u8]) -> Result<u64, wasmi::Error> {
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine).instantiate_and_start(&mut store, &module)?;
    let memory = instance.get_memory(&store, "memory").unwrap();
    let mut buf = [0u8; 8];
    memory.read(&store, 65_528, &mut buf).unwrap();
    Ok(u64::from_le_bytes(buf))
}

#[test]
fn later_active_segments_replace_only_the_overlapping_bytes() {
    let bytes = literals(65_533);
    let expected = initial_word(&bytes).unwrap();
    assert_eq!(expected.to_le_bytes(), [0, 1, 2, 3, 4, 10, 11, 12]);
    let module = Module::parse(&bytes);
    let observed = load_word(&module.initial, &u32v(65_528));
    assert_eq!(observed.as_u64(), Some(expected));
}

#[test]
fn no_proof_is_possible_when_instantiation_would_fail() {
    for offset in [65_534, -1] {
        let bytes = literals(offset);
        assert!(initial_word(&bytes).is_err());
        assert!(std::panic::catch_unwind(|| Module::parse(&bytes)).is_err());
    }
}

#[test]
fn a_byte_store_checks_the_effective_address_and_only_replaces_its_low_byte() {
    use wasm_encoder::{self as w, Instruction as I};
    let mut types = w::TypeSection::new();
    types.ty().function([w::ValType::I64], [w::ValType::I64]);
    let mut funcs = w::FunctionSection::new();
    funcs.function(0);
    let mut memory = w::MemorySection::new();
    memory.memory(w::MemoryType {
        minimum: 1,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut exports = w::ExportSection::new();
    exports.export("poke", w::ExportKind::Func, 0);
    let mut code = w::CodeSection::new();
    let mut poke = w::Function::new([]);
    let at = |offset| w::MemArg {
        offset,
        align: 0,
        memory_index: 0,
    };
    for op in [
        I::LocalGet(0),
        I::I32WrapI64,
        I::I64Const(0x7fab),
        I::I64Store8(at(3)),
        I::I32Const(65528),
        I::I64Load(at(0)),
        I::End,
    ] {
        poke.instruction(&op);
    }
    code.function(&poke);
    let mut data = w::DataSection::new();
    data.active(0, &w::ConstExpr::i32_const(65528), [1, 2, 3, 4, 5, 6, 7, 8]);
    let mut bytes = w::Module::new();
    bytes
        .section(&types)
        .section(&funcs)
        .section(&memory)
        .section(&exports)
        .section(&code)
        .section(&data);
    let bytes = bytes.finish();
    let symbolic = Module::parse(&bytes);
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &bytes[..]).unwrap();
    for base in [65525u64, 65529, 65532, 65533, u32::MAX as u64] {
        let mut store = wasmi::Store::new(&engine, ());
        let instance = wasmi::Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let run = instance.get_typed_func::<i64, i64>(&store, "poke").unwrap();
        let actual = run.call(&mut store, base as i64);
        let predicted = symbolic.run("poke", &[word(base)]);
        assert_eq!(actual.is_err(), base > 65532);
        assert_eq!(predicted.trap.simplify().as_bool(), Some(actual.is_err()));
        if let Ok(value) = actual {
            let mut expected = [1, 2, 3, 4, 5, 6, 7, 8];
            expected[base as usize - 65525] = 0xab;
            assert_eq!(value.to_le_bytes(), expected);
            assert_eq!(predicted.word.simplify().as_u64(), Some(value as u64));
        }
    }
}

#[path = "adapters.rs"]
mod adapters;
#[path = "symbols.rs"]
mod symbols;
