//! Recognize a closed, untaken view expression. This pass only runs
//! after proving the selector. It never speculates either arm or assumes
//! a slice, element read or append would succeed if actually executed.
use super::*;

fn view(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Array(..) | Ty::Slice(..) | Ty::Vec(_) | Ty::Bytes | Ty::BytesN(_)
    )
}

fn operation(c: &Call) -> bool {
    use Ty::{Bool, Bytes, BytesN, Vec as Vector, U32};
    match (&c.op, c.args.as_slice(), &c.ret) {
        (Op::Literal(_), [], _) => literal(c).is_some(),
        // Text is already represented by bytes. Only a retyping is
        // allowed here. UTF-8 validation and conversions stay live.
        (Op::Representation, [Ty::OwnedText], Ty::Text(_))
        | (Op::Representation, [Ty::Text(_) | Ty::OwnedText], Bytes) => true,
        (Op::Representation, [Ty::Text(_) | Ty::OwnedText], Ty::Slice(t, _)) => **t == Ty::U8,
        (Op::Representation, [from], to) => view(from) && view(to),
        // as_chunks builds each row using a typed single-element
        // vector or the empty view. Treat only positional packs as
        // local views. Record construction has a different wire shape.
        (Op::Pack(fields), args, Vector(t)) => {
            fields.is_empty() && args.iter().all(|arg| arg == t.as_ref())
        }
        (Op::Arithmetic(op), [U32, U32], Bool) => {
            matches!(op.as_str(), "==" | "!=" | "<" | ">" | "<=" | ">=")
        }
        (Op::Host(name), args, ty) => match (name.as_str(), args, ty) {
            ("vec_new", [], Vector(_)) | ("bytes_new", [], Bytes) => true,
            ("vec_slice", [Vector(t), U32, U32], Vector(out)) => t == out,
            ("vec_append", [Vector(a), Vector(b)], Vector(out)) => a == b && b == out,
            ("vec_get", [Vector(t) | Ty::Array(t, _), U32], out) => t.as_ref() == out,
            ("vec_len", [Vector(_)], U32)
            | ("bytes_slice", [Bytes | BytesN(_), U32, U32], Bytes)
            | ("bytes_append", [Bytes | BytesN(_), Bytes | BytesN(_)], Bytes)
            | ("bytes_get", [Bytes | BytesN(_), U32], U32)
            | ("bytes_len", [Bytes | BytesN(_)], U32) => true,
            _ => false,
        },
        _ => false,
    }
}

// A branch must compute exactly one value without borrowing operands
// from the parent stack. Only locals, the operations above and closed
// nested selections are admitted. In particular no assignments, calls
// into user code, ledger effects, assertions, returns or loops.
fn result<'a>(types: &'a [Ty], code: &'a [Step]) -> Option<&'a Ty> {
    let mut stack = vec![];
    for step in code {
        let value = match step {
            Step::Get(i) => types.get(*i as usize)?,
            Step::Call(c) if operation(c) => {
                let base = stack.len().checked_sub(c.args.len())?;
                if !stack[base..].iter().copied().eq(&c.args) {
                    return None;
                }
                stack.truncate(base);
                &c.ret
            }
            Step::If(left, right) if stack.pop() == Some(&Ty::Bool) => {
                let yes = result(types, left)?;
                if yes != result(types, right)? {
                    return None;
                }
                yes
            }
            _ => return None,
        };
        stack.push(value);
    }
    match stack.as_slice() {
        [value] => Some(*value),
        _ => None,
    }
}

pub(super) fn inactive(types: &[Ty], arm: &[Step]) -> bool {
    result(types, arm).is_some_and(view)
}
