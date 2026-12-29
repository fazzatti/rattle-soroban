//! SDK Debug follows declaration order, although the wire map is sorted.
//! Read all Val handles in an argument vector before constructing text.
use super::*;
mod batch;

pub(super) fn has_arguments(name: &str) -> bool {
    matches!(
        name,
        "ContractContext" | "Context" | "CreateContractWithConstructorHostFnContext"
    )
}

impl Scope<'_> {
    pub(super) fn debug_record(&mut self, name: &str, value: &Expr) -> Res<Expr> {
        let mut code = vec![];
        let arguments = has_arguments(name).then(|| {
            let text = render(Render::AuthArgs(value.ty.clone()), value.clone());
            self.save(text, &mut code)
        });
        let body = self.record_text(name, value, arguments.as_ref())?;
        Ok(pattern::append(code, body))
    }

    pub(super) fn record_text(
        &mut self,
        name: &str,
        value: &Expr,
        arguments: Option<&Expr>,
    ) -> Res<Expr> {
        if let ("Context" | "Executable" | "ContractExecutable", Data::Union(variants)) =
            (name, &self.defs.types[name])
        {
            // A validated SDK union contains exactly one of these
            // variants. Read only the selected payload.
            let mut rest = None;
            for (case, fields) in variants {
                let fields = self.union_fields(value, fields);
                let body = if let Some(field) = fields.first() {
                    let text = match (&field.ty, arguments) {
                        (Ty::Named(child), Some(args)) => {
                            let mut code = vec![];
                            let child_value = self.save(field.clone(), &mut code);
                            let body = self.record_text(child, &child_value, Some(args))?;
                            pattern::append(code, body)
                        }
                        _ => self.debug_value(field.clone())?,
                    };
                    wrapped(&format!("{case}("), text)
                } else {
                    text(case)
                };
                rest = Some(if let Some(previous) = rest {
                    select(self.union_case(value, case)?, body, previous)
                } else {
                    body
                });
            }
            return rest.ok_or("empty SDK union has no Debug representation".into());
        }
        let keys: &[&str] = match name {
            "ContractContext" => &["contract", "fn_name", "args"],
            "ContractExecutableRef" => &["owner", "tag"],
            "CreateContractHostFnContext" => &["executable", "salt"],
            "CreateContractWithConstructorHostFnContext" => {
                &["executable", "salt", "constructor_args"]
            }
            _ => return Err(format!("no guest Debug implementation for {name}")),
        };
        let mut pieces = vec![text(&format!("{name} {{ "))];
        for (i, key) in keys.iter().enumerate() {
            let separator = if i == 0 { "" } else { ", " };
            pieces.push(text(&format!("{separator}{key}: ")));
            if let ("args" | "constructor_args", Some(args)) = (*key, arguments) {
                pieces.push(args.clone());
            } else {
                let field = self.project(value.clone(), (*key).into())?;
                // The argument capture has already decoded and checked
                // this entire SDK record. Debug redacts these fields,
                // so no second host read of the value is necessary.
                pieces.push(match (&field.ty, arguments) {
                    (Ty::Address, Some(_)) => text("Address(..)"),
                    (Ty::Symbol, Some(_)) => text("Symbol(..)"),
                    _ => self.debug_value(field)?,
                });
            }
        }
        pieces.push(text(" }"));
        Ok(joined(pieces))
    }
}

// A decode reconstructs dense SDK values from sparse records. Those
// intermediate maps would consume relative handles before Debug reads
// the arguments. When a debug observation immediately follows the decode,
// read from its original operand first. The observation performs the same
// checked decode in SDK order, retaining fields locally. Leave the ordinary
// conversion in place for all other uses, including serialization.
//
// Only follow contiguous local copies. Never move an expression across a
// call, control-flow boundary, conditional effect or a second evaluation.
pub(in super::super) fn capture_arguments(code: &mut [Step]) {
    for end in 2..code.len() {
        if let [Step::Call(
            call @ Call {
                op: Op::Render(Render::AuthLists(fields)),
                ..
            },
        ), Step::Set(out)] = &code[end - 1..=end]
        {
            if let Some((start, moved)) = batch::plan(&code[..end - 1], call, fields, *out) {
                code[start..=end].rotate_right(moved.len());
                code[start..start + moved.len()].clone_from_slice(&moved);
            }
            continue;
        }
        let [Step::Get(from), Step::Call(Call {
            op: Op::Render(Render::AuthArgs(ty)),
            ..
        }), Step::Set(out)] = &code[end - 2..=end]
        else {
            continue;
        };
        let mut slot = *from;
        let mut next = end - 2;
        while next >= 2 {
            let [step, Step::Set(write)] = &code[next - 2..next] else {
                break;
            };
            if *write != slot || write == out {
                break;
            }
            match step {
                Step::Get(input) => {
                    slot = *input;
                    next -= 2;
                }
                Step::Call(decode)
                    if next >= 3
                        && decode.ret == *ty
                        && matches!(decode.op, Op::Convert | Op::Check) =>
                {
                    let start = next - 3;
                    let Step::Get(input) = code[start] else { break };
                    if input == *out {
                        break;
                    }
                    let args = decode.args.clone();
                    code[start..=end].rotate_right(3);
                    code[start] = Step::Get(input);
                    if let Step::Call(render) = &mut code[start + 1] {
                        render.args = args;
                    }
                    break;
                }
                _ => break,
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/format_capture.rs"]
mod tests;
