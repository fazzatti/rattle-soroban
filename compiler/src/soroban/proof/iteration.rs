//! Proof by composition for a final range loop over an immutable input.
//! Check the prelude once. Then re-enter with arbitrary storage and an
//! arbitrary in-range index. The only values carried between iterations
//! are the arguments, storage and control variables checked below.
use super::*;
use std::borrow::Cow;

pub(super) struct Unit<'a> {
    pub method: Cow<'a, Method>,
    pub item: Option<&'a str>,
}

pub(super) fn units<'a>(p: &'a Program, entries: &[&'a Method]) -> Res<Vec<Unit<'a>>> {
    let mut units = vec![];
    for &m in entries {
        if let Some(plan) = &m.iteration {
            let (entry, item) = split(p, m, plan)?;
            units.push(Unit {
                method: Cow::Owned(entry),
                item: None,
            });
            units.push(Unit {
                method: Cow::Owned(item),
                item: Some(&plan.index),
            });
        } else {
            units.push(Unit {
                method: Cow::Borrowed(m),
                item: None,
            });
        }
    }
    Ok(units)
}

fn independent(code: &[Step], args: u32, index: Option<u32>) -> bool {
    code.iter().all(|s| match s {
        Step::If(a, b) => independent(a, args, index) && independent(b, args, index),
        Step::Get(k) => *k < args || index.is_none_or(|slot| *k >= slot),
        Step::Set(k) => *k >= args && index.is_none_or(|slot| *k > slot + 1),
        Step::Return | Step::While(..) => false,
        _ => true,
    })
}

fn split(p: &Program, m: &Method, plan: &Iteration) -> Res<(Method, Method)> {
    let args = p.defs.functions[&m.name].args.len() as u32;
    let invalid = "expected a terminal vector loop with a fixed index increment";
    // Parameter checks consist of get, typed check and set per input.
    let prologue = 3 * args as usize;
    // Match the same initial state as the range lowering. The loop must
    // be last, with the argument's exact length and adjacent fresh locals.
    let (prefix, index, vector, len, bound, test, body) = match &m.code[..] {
        [prefix @ .., zero, Step::Set(index), Step::Get(vector), len, Step::Set(bound), Step::While(test, body)]
            if *vector == plan.collection
                && *index >= args
                && index.checked_add(1) == Some(*bound)
                && *zero == Expr::literal(Ty::U32, 0).code[0]
                && matches!(len,Step::Call(Call{op:Op::Host(id),..}) if id == "vec_len")
                && prefix.len() >= prologue =>
        {
            (prefix, index, vector, len, bound, test, body)
        }
        _ => return Err(invalid.into()),
    };
    let slot = |n| Expr::one(Ty::U32, Step::Get(n));
    let condition = Expr::call(
        Op::Arithmetic("<".into()),
        vec![slot(*index), slot(*bound)],
        Ty::Bool,
    );
    let advance = Expr::call(
        Op::Arithmetic("+".into()),
        vec![slot(*index), Expr::literal(Ty::U32, 1)],
        Ty::U32,
    );
    let mut suffix = vec![Step::Drop];
    suffix.extend(advance.code);
    suffix.push(Step::Set(*index));
    suffix.extend(Expr::void().code);
    let step = body
        .strip_suffix(&suffix[..])
        .filter(|_| *test == condition.code)
        .ok_or(invalid)?;
    // Prefix locals are out of scope for an independent step. Disallow
    // early exits and changes to arguments, index or upper bound.
    if !independent(&prefix[prologue..], args, None) || !independent(step, args, Some(*index)) {
        return Err("item loops cannot carry local state, reassign inputs, return early or nest unbounded loops".into());
    }
    let mut entry = m.clone();
    entry.iteration = None;
    entry.code.pop();
    entry.code.extend(Expr::void().code);
    // Re-establish the typed input checks and the exact length calculation,
    // independent of the prefix's path conditions. On entry i < len implies
    // i + 1 fits u32, so the checked increment advances to the next item.
    let mut code = prefix[..prologue].to_vec();
    code.extend([
        Step::Get(args),
        Step::Set(*index),
        Step::Get(*vector),
        len.clone(),
        Step::Set(*bound),
    ]);
    code.extend(Expr::call(Op::Assert, vec![condition], Ty::Void).code);
    code.push(Step::Drop);
    code.extend_from_slice(body);
    let item = Method {
        name: m.name.clone(),
        locals: m.locals.clone(),
        rules: plan.rules.clone(),
        code,
        iteration: None,
    };
    Ok((entry, item))
}

#[cfg(test)]
#[path = "../../../tests/internal/iteration.rs"]
mod tests;
