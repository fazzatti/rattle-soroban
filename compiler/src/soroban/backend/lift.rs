//! Replay accepts precisely the closed, canonical compiler output. This
//! binds every helper template, constant, import and interface entry. Lift
//! method bodies from the actual Wasm, including their call order and operands.
use super::*;
use wasmparser::{Operator as W, OperatorsReader, Parser, Payload};

// Only the canonical encoder supplies this map. Never recover a type
// from a raw word or from the number of a shared Wasm function. A no-code
// adapter is a proven local.get 0 with one argument and no other operation.
#[derive(Default)]
struct Cursor<'a> {
    base: usize,
    remaining: &'a [Site],
    blocks: Vec<(u32, bool)>,
}

impl Cursor<'_> {
    fn here(&self, input: &OperatorsReader) -> Option<Action> {
        self.remaining
            .first()
            .filter(|s| self.base + s.at == input.original_position())
            .map(|s| s.action)
    }

    fn visit(
        &mut self,
        input: &mut OperatorsReader,
        layout: &Layout,
        methods: &[Method],
        code: &mut Code,
    ) -> Res<bool> {
        let Some((site, rest)) = self.remaining.split_first() else {
            return Ok(false);
        };
        if self.base + site.at != input.original_position() {
            return Ok(false);
        }
        self.remaining = rest;
        let (helper, address, predicate) = match site.action {
            Action::Initialize(target) => {
                if !matches!(input.read(),Ok(W::Call{function_index}) if function_index == target)
                    || !matches!(input.read(), Ok(W::Drop))
                {
                    return Err("incorrect memory initialization".into());
                }
                return Ok(true);
            }
            Action::Invoke(id) => {
                let Some((method, &physical)) = methods.get(id).zip(layout.body_for_method.get(id))
                else {
                    return Err("missing direct call target".into());
                };
                if !matches!(input.read(),Ok(W::Call{function_index}) if function_index==layout.method(physical))
                {
                    return Err("incorrect relocated method call".into());
                }
                code.push(Step::Invoke(method.name.clone()));
                return Ok(true);
            }
            Action::Reject { id, discard } => {
                layout.errors.lift_guard(input, code, id, discard)?;
                return Ok(true);
            }
            Action::Propagate { slot, depth } => {
                layout.errors.lift_propagation(input, code, slot, depth)?;
                return Ok(true);
            }
            Action::Adapter { helper, address } => (helper, address, false),
            Action::Frame { helper, .. } => (helper, None, false),
            Action::Predicate(helper)
            | Action::AssertPredicate(helper)
            | Action::StatementPredicate(helper)
            | Action::ExitPredicate(helper)
            | Action::LoopPredicate(helper) => (helper, None, true),
            Action::LoopDrop => {
                if !matches!(code.last(), Some(Step::Bounded(..))) {
                    return Err("discarded loop result lacks a bounded loop".into());
                }
                code.push(Step::Drop);
                return Ok(true);
            }
            Action::Group(group) => {
                group.lift(input, layout, code)?;
                return Ok(true);
            }
            Action::Entry(pair) => {
                pair.lift(input, layout, code)?;
                return Ok(true);
            }
            Action::Copy(step) => {
                step.lift(input, code)?;
                return Ok(true);
            }
            Action::Local(rename) => {
                rename.lift(input, code)?;
                return Ok(true);
            }
            Action::CheckedRead(width) => {
                linear::indexed::restore(code, width)?;
                return Ok(true);
            }
            Action::Recheck(helper) => {
                let c = layout
                    .repeated(code, helper)
                    .ok_or("missing identical sentinel check")?;
                code.push(Step::Call(c.clone()));
                return Ok(true);
            }
            Action::Guarded { slot, helper } => {
                let call = match layout.helpers.get(helper) {
                    Some(Helper::Typed(call))
                        if matches!(call.op, Op::Unwrap | Op::UnwrapError)
                            && layout.accepted.contains_key(&helper)
                            && code.last() == Some(&Step::Get(slot)) =>
                    {
                        call
                    }
                    _ => return Err("incorrect guarded outcome read".into()),
                };
                code.push(Step::Call(call.clone()));
                return Ok(true);
            }
            Action::FixedRead(id) => {
                let read = &layout.fixed_reads[id];
                if !matches!(input.read(), Ok(W::I32WrapI64))
                    || !matches!(input.read(), Ok(W::I64Load{memarg})
                        if memarg.memory==0 && memarg.align==3 && memarg.offset==read.offset)
                {
                    return Err("incorrect literal fixed-array load".into());
                }
                code.extend(read.calls.iter().cloned().map(Step::Call));
                return Ok(true);
            }
            Action::Fold(fold) => {
                match fold {
                    Fold::Pass(x) => code.extend([Step::Set(x), Step::Get(x)]),
                    Fold::Transfer { from, helper, to } => {
                        code.push(Step::Get(from));
                        if let Some(id) = helper {
                            let call = layout
                                .identity_call(id)
                                .ok_or("expected a unary identity adapter")?;
                            code.push(Step::Call(call.clone()));
                        }
                        code.push(to.map_or(Step::Drop, Step::Set));
                    }
                    Fold::Read { slot, source } => {
                        if !matches!(input.read(), Ok(W::LocalGet { local_index }) if local_index == source)
                        {
                            return Err("incorrect source for a shared local read".into());
                        }
                        code.push(Step::Get(slot));
                    }
                    Fold::Pop(x) => {
                        if !matches!(input.read(), Ok(W::Drop)) {
                            return Err("expected a dead-store drop".into());
                        }
                        code.push(Step::Set(x));
                    }
                    Fold::Constant(i) | Fold::Store { id: i, .. } => {
                        let (Helper::Typed(call) | Helper::Buffer(call)) = &layout.helpers[i]
                        else {
                            return Err("expected a discarded typed constant".into());
                        };
                        if !call.args.is_empty()
                            || !matches!(layout.bindings[i], Binding::Constant(_))
                        {
                            return Err("discarded adapter is not constant".into());
                        }
                        code.push(Step::Call(call.clone()));
                        code.push(if let Fold::Store { slot, .. } = fold {
                            Step::Set(slot)
                        } else {
                            Step::Drop
                        });
                    }
                }
                return Ok(true);
            }
        };
        if let Some(address) = address {
            if !matches!(input.read(), Ok(W::I64Const { value }) if value == address.packed) {
                return Err("incorrect private buffer address".into());
            }
            if let Some(slot) = address.counter {
                if !matches!(input.read(), Ok(W::LocalGet {local_index}) if local_index == slot)
                    || !matches!(input.read(), Ok(W::I64Add))
                {
                    return Err("incorrect private buffer displacement".into());
                }
            }
        }
        if let Helper::Window(write) = &layout.helpers[helper] {
            if address.is_none()
                || !matches!(layout.bindings[helper],Binding::Call(f) if matches!(input.read(), Ok(W::Call {function_index}) if function_index==f))
            {
                return Err("incorrect private writeback call".into());
            }
            write.restore(code)?;
            return Ok(true);
        }
        let call = match &layout.helpers[helper] {
            Helper::Typed(call)
            | Helper::Buffer(call)
            | Helper::Keyed(call)
            | Helper::Prepend(call)
            | Helper::BoundedProduct(call)
            | Helper::Scale(call, _)
            | Helper::Packed(call) => call,
            Helper::Endian(pair) => pair.restore(code, address.is_some(), predicate)?,
            Helper::ArithmeticTuple(tuple) => tuple.restore(code, address.is_some(), predicate)?,
            Helper::Headroom(test) => test.restore(code, address.is_some(), predicate)?,
            Helper::Ceiling(test) => test.restore(code, address.is_some(), predicate)?,
            Helper::Search(search) => search.restore(code, address.is_some(), predicate)?,
            _ => return Err("internal helper in a method call site".into()),
        };
        let binding = if predicate {
            if matches!(site.action, Action::AssertPredicate(_)) {
                layout.guard(helper)
            } else {
                layout.predicate(helper)
            }
            .ok_or("missing native predicate template")?
        } else {
            layout.bindings[helper]
        };
        let frame = match site.action {
            Action::Frame { first, .. } => Some(first),
            _ => None,
        };
        if frame.is_some() != matches!(binding,Binding::Inline(n) if layout.templates[n].framed()) {
            return Err("incorrect inline adapter frame".into());
        }
        let expected = match binding {
            Binding::Call(function_index) => Some(W::Call { function_index }),
            Binding::Constant(value) => Some(W::I64Const { value }),
            Binding::Identity => None,
            Binding::Inline(id) => {
                let bytes = &layout.templates[id].bytes;
                let expected = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
                for encoded in expected {
                    let mut expected = encoded.unwrap();
                    if let W::LocalSet { local_index }
                    | W::LocalGet { local_index }
                    | W::LocalTee { local_index } = &mut expected
                    {
                        *local_index += frame.unwrap();
                    }
                    if !matches!(input.read(), Ok(op) if op == expected) {
                        return Err("incorrect inline adapter instruction".into());
                    }
                }
                None
            }
        };
        if let Some(expected) = expected {
            if !matches!(input.read(), Ok(op) if op == expected) {
                return Err("incorrect typed adapter instruction".into());
            }
        }
        // The native result is an i32 only until this exact consumer.
        // Restore the ordinary typed comparison for the logical proof.
        if matches!(site.action, Action::AssertPredicate(_)) {
            // The complete trap sequence was read as part of the inline
            // template. Recover both typed calls and the consumed unit.
            code.extend([
                Step::Call(call.clone()),
                Step::Call(assertion()),
                Step::Drop,
            ]);
            return Ok(true);
        }
        if matches!(site.action, Action::ExitPredicate(_)) {
            let mut lookahead = input.clone();
            let first = lookahead.read();
            let op = if matches!(first, Ok(W::I32Eqz)) {
                lookahead.read()
            } else {
                first
            };
            if !matches!(op, Ok(W::BrIf { .. })) {
                return Err("native predicate lacks its conditional exit".into());
            }
        } else if predicate {
            let expected = match site.action {
                Action::StatementPredicate(_) | Action::LoopPredicate(_) => {
                    wasmparser::BlockType::Empty
                }
                _ => wasmparser::BlockType::Type(wasmparser::ValType::I64),
            };
            if !matches!(input.clone().read(), Ok(W::If { blockty }) if blockty == expected) {
                return Err("native predicate lacks its consuming if".into());
            }
        }
        code.push(Step::Call(call.clone()));
        Ok(true)
    }
}

// The exact delimiter is part of the encoding. Never let an unexpected
// instruction end a branch early even if the emitter changes.
fn read(
    input: &mut OperatorsReader,
    program: &Program,
    layout: &Layout,
    stop: W,
    mut cursor: Cursor,
) -> Res<Code> {
    let code = part(input, program, layout, stop, 0, &mut cursor)?;
    if !cursor.remaining.is_empty() {
        return Err("unconsumed typed adapter site".into());
    }
    Ok(code)
}

fn part(
    input: &mut OperatorsReader,
    program: &Program,
    layout: &Layout,
    stop: W,
    depth: u32,
    cursor: &mut Cursor,
) -> Res<Code> {
    let mut code = vec![];
    let boundary = loop {
        // A guard may itself contain a one-armed conditional. End it
        // at the recorded comparison only, never at an arbitrary if.
        let guard = matches!(cursor.here(input), Some(Action::LoopPredicate(_)));
        if cursor.visit(input, layout, &program.methods, &mut code)? {
            if guard {
                if stop != W::I32Eqz {
                    return Err("native loop guard outside a counted test".into());
                }
                return Ok(code);
            }
            continue;
        }
        let step = match input.read().unwrap() {
            W::I64Eqz if stop == W::I32Eqz => break input.read().unwrap(),
            W::I32Eqz => {
                let Ok(W::BrIf { relative_depth }) = input.read() else {
                    return Err("bounded loop guard lacks its word test".into());
                };
                exits::restore(&mut code, &cursor.blocks, depth, relative_depth, true)?;
                continue;
            }
            W::BrIf { relative_depth } => {
                exits::restore(&mut code, &cursor.blocks, depth, relative_depth, false)?;
                continue;
            }
            // The back edge of a counted loop starts with a read of
            // its private slot. No ordinary local can have this index.
            op @ W::LocalGet { .. } if op == stop => break op,
            W::LocalGet { local_index } => Step::Get(local_index),
            W::LocalSet { local_index } => Step::Set(local_index),
            W::LocalTee { local_index } => {
                // The same value is saved and left on the operand stack.
                code.push(Step::Set(local_index));
                Step::Get(local_index)
            }
            W::Drop => Step::Drop,
            W::Return => Step::Return,
            // Private array input setup is the sole untyped prologue.
            W::I64Const { value } if value >= 0 && value % 8 == 0 => {
                let index = match input.read() {
                    Ok(W::Call { function_index }) => function_index.checked_sub(layout.imports),
                    _ => None,
                };
                let helper = index.and_then(|i| layout.retained.get(i as usize));
                if !matches!(helper, Some(&i) if matches!(layout.helpers[i], Helper::ArrayInput)) {
                    return Err("unexpected method instruction after buffer address".into());
                }
                let Some(Step::Get(slot)) = code.pop() else {
                    return Err("array input lacks a source argument".into());
                };
                assert_eq!(input.read().unwrap(), W::LocalSet { local_index: slot });
                continue;
            }
            W::Call { .. } => return Err("unexpected call without a typed adapter site".into()),
            W::I64Const { value } if (-65536..=-1).contains(&value) => {
                // As with the ordinary while template, canonical equality
                // fixed the scratch slot. Recover both executable regions
                // and the count directly from their Wasm instructions.
                let W::LocalSet { local_index } = input.read().unwrap() else {
                    return Err("bounded loop lacks a counter".into());
                };
                let get = || W::LocalGet { local_index };
                let empty = wasmparser::BlockType::Empty;
                assert_eq!(input.read().unwrap(), W::Loop { blockty: empty });
                let test = part(input, program, layout, W::I32Eqz, depth + 1, cursor)?;
                for op in [
                    W::If { blockty: empty },
                    get(),
                    W::I64Eqz,
                    W::If {
                        blockty: wasmparser::BlockType::Empty,
                    },
                    W::Unreachable,
                    W::End,
                ] {
                    assert_eq!(input.read().unwrap(), op);
                }
                let mut body = part(input, program, layout, get(), depth + 2, cursor)?;
                assert_eq!(body.pop(), Some(Step::Drop));
                let stride = match input.read() {
                    Ok(W::I64Const { value: step })
                        if step > 0 && value % step == 0 && -value / step <= 64 =>
                    {
                        step
                    }
                    _ => return Err("invalid bounded loop stride".into()),
                };
                for op in [
                    W::I64Add,
                    W::LocalSet { local_index },
                    W::Br { relative_depth: 1 },
                    W::End,
                    W::End,
                ] {
                    assert_eq!(input.read().unwrap(), op);
                }
                if !matches!(cursor.here(input), Some(Action::LoopDrop)) {
                    assert_eq!(input.read().unwrap(), W::I64Const { value: 2 });
                }
                Step::Bounded(test, body, (-value / stride) as u32)
            }
            W::I32WrapI64 => continue,
            W::If {
                blockty: wasmparser::BlockType::Empty,
            } => {
                // Reconstruct the exact logical statement, with the
                // original guard and every branch-local operation.
                let mut yes = part(input, program, layout, W::End, depth + 1, cursor)?;
                let no = Expr::void().code;
                yes.extend_from_slice(&no);
                code.push(Step::If(yes, no));
                Step::Drop
            }
            W::If {
                blockty: wasmparser::BlockType::Type(wasmparser::ValType::I64),
            } => Step::If(
                part(input, program, layout, W::Else, depth + 1, cursor)?,
                part(input, program, layout, W::End, depth + 1, cursor)?,
            ),
            W::Block {
                blockty: wasmparser::BlockType::Type(wasmparser::ValType::I64),
            } => {
                cursor.blocks.push((depth + 1, false));
                let inner = part(input, program, layout, W::End, depth + 1, cursor)?;
                cursor.blocks.pop();
                Step::Block(inner)
            }
            W::Br { relative_depth } if stop != (W::Br { relative_depth }) => {
                let n = cursor
                    .blocks
                    .iter()
                    .rev()
                    .position(|&(level, _)| depth - level == relative_depth)
                    .ok_or("branch does not target a local result block")?;
                if cursor.blocks[cursor.blocks.len() - 1 - n].1 && code.pop() != Some(Step::Drop) {
                    return Err("discarded exit lacks a drop".into());
                }
                Step::Leave(n as u32)
            }
            W::Block {
                blockty: wasmparser::BlockType::Empty,
            } if !matches!(input.clone().read(), Ok(W::Loop { .. })) => {
                cursor.blocks.push((depth + 1, true));
                let mut inner = part(input, program, layout, W::End, depth + 1, cursor)?;
                cursor.blocks.pop();
                if inner.pop() != Some(Step::Drop) {
                    return Err("discarded block lacks a final drop".into());
                }
                code.push(Step::Block(inner));
                Step::Drop
            }
            W::Block { .. } => {
                // decode() has already checked every byte against the
                // canonical template. Lift both executable parts of the loop.
                assert!(matches!(input.read().unwrap(), W::Loop { .. }));
                let test = part(input, program, layout, W::I64Eqz, depth + 2, cursor)?;
                assert!(matches!(
                    input.read().unwrap(),
                    W::BrIf { relative_depth: 1 }
                ));
                let mut body = part(
                    input,
                    program,
                    layout,
                    W::Br { relative_depth: 0 },
                    depth + 2,
                    cursor,
                )?;
                assert_eq!(body.pop(), Some(Step::Drop));
                assert!(matches!(input.read().unwrap(), W::End));
                assert!(matches!(input.read().unwrap(), W::End));
                assert!(matches!(input.read().unwrap(), W::I64Const { value: 2 }));
                Step::While(test, body)
            }
            other => break other,
        };
        code.push(step);
    };
    (boundary == stop)
        .then_some(code)
        .ok_or("unexpected method instruction at block boundary".into())
}

fn method(
    mut input: OperatorsReader,
    program: &Program,
    layout: &Layout,
    cursor: Cursor,
) -> Res<Code> {
    let code = read(&mut input, program, layout, W::End, cursor)?;
    input
        .eof()
        .then_some(code)
        .ok_or("trailing method instructions".into())
}

pub(in crate::soroban) fn decode(program: &mut Program, wasm: &[u8]) -> Res<()> {
    let (expected, layout) = encode(program)?;
    if expected != wasm {
        return Err("Wasm differs from the canonical module for this specification".into());
    }
    let functions = Parser::new(0)
        .parse_all(wasm)
        .filter_map(|p| {
            if let Payload::CodeSectionEntry(f) = p.unwrap() {
                Some(f)
            } else {
                None
            }
        })
        .skip(layout.retained.len())
        .collect::<Vec<_>>();
    // Canonical equality binds the export table and the alias map. Decode
    // each logical method separately, including all erased and inlined
    // sites specific to its source types, even when bytes are shared.
    for (i, &index) in layout.body_for_method.iter().enumerate() {
        let body = &functions[index];
        let input = body.get_operators_reader().unwrap();
        let cursor = Cursor {
            base: body.range().start,
            remaining: &layout.sites[i],
            blocks: vec![],
        };
        program.methods[i].code = method(input, program, &layout, cursor)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/internal/lift.rs"]
mod tests;
