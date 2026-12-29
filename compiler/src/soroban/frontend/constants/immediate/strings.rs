//! Reuse the SDK string constructor instead of copying literal bytes through
//! a temporary BytesObject. Both paths preserve all octets, including invalid
//! UTF-8. Raw host requests and observable relative handles stay unchanged.
use super::*;

// Moving a named initializer can reorder the shared data segment. A raw
// address can observe its layout even from an unrelated public method.
fn raw_memory(code: &[Step]) -> bool {
    code.iter().any(|s| match s {
        Step::Call(Call {
            op: Op::Host(id) | Op::ExplicitHost(id),
            ..
        }) => id.contains("linear_memory"),
        Step::Block(body) => raw_memory(body),
        Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
            raw_memory(a) || raw_memory(b)
        }
        _ => false,
    })
}

// An existing literal already pays for this constructor in every invocation.
// Do not add another import to a module with dynamic byte conversions.
pub(super) fn eligible(p: &Program) -> bool {
    p.methods.iter().any(|m| {
        m.code.iter().any(|s| {
            matches!(
                s,
                Step::Call(Call {
                    op: Op::Data(_),
                    ret: Ty::String,
                    ..
                })
            )
        })
    }) && !p.methods.iter().any(|m| raw_memory(&m.code))
}

fn bytes(t: &Ty) -> bool {
    matches!(t, Ty::Bytes | Ty::BytesN(_) | Ty::Text(_))
        || matches!(t, Ty::Array(b, _) | Ty::Slice(b, _) if **b == Ty::U8)
}

// Follow only representation changes. A check, slice, fresh object or other
// computation between the literal and the conversion must still execute.
pub(super) fn source<'a>(mut code: &'a [Step], mut ty: &'a Ty) -> Option<(usize, &'a Ty)> {
    while let Some((
        Step::Call(Call {
            op: Op::Representation,
            args,
            ret,
        }),
        rest,
    )) = code.split_last()
    {
        let [input] = args.as_slice() else {
            return None;
        };
        if ret != ty || !bytes(input) {
            return None;
        }
        code = rest;
        ty = input;
    }
    Some((code.len().checked_sub(1)?, ty))
}

pub(super) fn literal<'a>(step: &'a Step, ty: &Ty) -> Option<&'a [u8]> {
    let Step::Call(Call {
        op: Op::Data(data),
        args,
        ret,
    }) = step
    else {
        return None;
    };
    (args.is_empty()
        && ret == ty
        && (*ret == Ty::Bytes || matches!(ret, Ty::BytesN(n) if *n as usize == data.len())))
    .then_some(data.as_slice())
}

fn conversion(step: &Step) -> Option<&Ty> {
    let Step::Call(Call {
        op: Op::Host(name),
        args,
        ret: Ty::String,
    }) = step
    else {
        return None;
    };
    match args.as_slice() {
        [ty @ (Ty::Bytes | Ty::BytesN(_))] if name == "bytes_to_string" => Some(ty),
        _ => None,
    }
}

pub(super) fn rewrite(m: &mut Method, argc: usize, writes: &mut [u32], reads: &mut [u32]) {
    if !m.code.iter().any(|s| conversion(s).is_some()) {
        return;
    }
    // A named slice can be assigned before another argument is evaluated.
    // Restrict both ends to this block, and require one definition and one
    // use in the whole method, including all branch and loop bodies.
    let mut saved = BTreeMap::new();
    let mut edits = BTreeMap::new();
    for (at, step) in m.code.iter().enumerate() {
        if let Step::Set(id) = step {
            let i = *id as usize;
            if i >= argc && writes[i] == 1 && reads[i] == 1 && bytes(&m.locals[i]) {
                saved.insert(*id, at);
            }
            continue;
        }
        let Some(arg) = conversion(step) else {
            continue;
        };
        let Some((start, ty)) = source(&m.code[..at], arg) else {
            continue;
        };
        let data = if let Step::Get(id) = &m.code[start] {
            let i = *id as usize;
            let Some(&store) = saved.get(id).filter(|_| m.locals[i] == *ty) else {
                continue;
            };
            let Some((init, input)) = source(&m.code[..store], ty) else {
                continue;
            };
            let Some(data) = literal(&m.code[init], input) else {
                continue;
            };
            edits.insert(init, (store + 1, None));
            reads[i] = 0;
            writes[i] = 0;
            data
        } else {
            let Some(data) = literal(&m.code[start], ty) else {
                continue;
            };
            data
        };
        let string = Step::Call(Call {
            op: Op::Data(data.to_vec()),
            args: vec![],
            ret: Ty::String,
        });
        edits.insert(start, (at + 1, Some(string)));
    }
    if !edits.is_empty() {
        let mut old = std::mem::take(&mut m.code).into_iter();
        let mut next = 0;
        for (at, (end, replacement)) in edits {
            m.code.extend(old.by_ref().take(at - next));
            let _ = old.nth(end - at - 1);
            m.code.extend(replacement);
            next = end;
        }
        m.code.extend(old);
    }
}

#[cfg(test)]
#[path = "../../../../../tests/internal/string_literals.rs"]
mod tests;
