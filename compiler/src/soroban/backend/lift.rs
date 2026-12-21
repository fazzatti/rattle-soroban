//! Replay accepts precisely the closed, canonical compiler output. This
//! binds every helper template, constant, import and interface entry. Lift
//! method bodies from the actual Wasm, including their call order and operands.
use super::*;
use wasmparser::{Operator as W, OperatorsReader, Parser, Payload};

// The exact delimiter is part of the encoding. Never let an unexpected
// instruction end a branch early even if the emitter changes.
fn read(input: &mut OperatorsReader, program: &Program, layout: &Layout, stop: W) -> Res<Code> {
    let mut code = vec![];
    let boundary = loop {
        let step = match input.read().unwrap() {
            W::LocalGet { local_index } => Step::Get(local_index),
            W::LocalSet { local_index } => Step::Set(local_index),
            W::LocalTee { local_index } => {
                // The same value is saved and left on the operand stack.
                code.push(Step::Set(local_index));
                Step::Get(local_index)
            }
            W::Drop => Step::Drop,
            W::Return => Step::Return,
            W::Call { function_index } => {
                let index = (function_index - layout.imports) as usize;
                if let Some(Helper::Typed(helper)) = layout.helpers.get(index) {
                    Step::Call(helper.clone())
                } else {
                    let method = &program.methods[index - layout.helpers.len()];
                    Step::Invoke(method.name.clone())
                }
            }
            W::I32WrapI64 => continue,
            W::If { .. } => Step::If(
                read(input, program, layout, W::Else)?,
                read(input, program, layout, W::End)?,
            ),
            W::Block { .. } => {
                // decode() has already checked every byte against the
                // canonical template. Lift both executable parts of the loop.
                assert!(matches!(input.read().unwrap(), W::Loop { .. }));
                let test = read(input, program, layout, W::I64Eqz)?;
                assert!(matches!(
                    input.read().unwrap(),
                    W::BrIf { relative_depth: 1 }
                ));
                let mut body = read(input, program, layout, W::Br { relative_depth: 0 })?;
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

fn method(mut input: OperatorsReader, program: &Program, layout: &Layout) -> Res<Code> {
    let code = read(&mut input, program, layout, W::End)?;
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
        .skip(layout.helpers.len());
    for (i, body) in functions.enumerate() {
        let input = body.get_operators_reader().unwrap();
        program.methods[i].code = method(input, program, &layout)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/internal/lift.rs"]
mod tests;
