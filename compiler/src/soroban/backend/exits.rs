//! A discard after a bounded block means no exit ever needs to carry
//! a result. A conditional exit may bypass an empty arm, but the guard,
//! body, counter check and every computation of a nonliteral value stay.
use super::*;

pub(super) fn discarded(inner: &[Step], next: Option<&Step>) -> bool {
    matches!(next, Some(Step::Drop)) && matches!(inner.last(), Some(Step::Bounded(..)))
}

fn unit(s: &Step) -> bool {
    matches!(s,Step::Call(Call{op:Op::Literal(k),args,ret:Ty::Void}) if k=="0" && args.is_empty())
}

pub(super) fn conditional(
    yes: &[Step],
    no: &[Step],
    next: Option<&Step>,
    blocks: &[(u32, bool)],
    depth: u32,
) -> Option<(bool, u32)> {
    if !matches!(next, Some(Step::Drop)) {
        return None;
    }
    let (invert, n) = match (yes, no) {
        ([a, Step::Leave(n)], [b]) if unit(a) && unit(b) => (false, *n),
        ([a], [b, Step::Leave(n)]) if unit(a) && unit(b) => (true, *n),
        _ => return None,
    };
    let &(target, empty) = blocks.iter().rev().nth(n as usize)?;
    empty.then(|| (invert, depth - target))
}

pub(super) fn restore(
    code: &mut Code,
    blocks: &[(u32, bool)],
    depth: u32,
    relative: u32,
    invert: bool,
) -> Res<()> {
    let n = blocks
        .iter()
        .rev()
        .position(|&(target, empty)| empty && depth - target == relative)
        .ok_or("conditional exit does not target a discarded block")?;
    let mut leave = Expr::void().code;
    leave.push(Step::Leave(n as u32));
    let keep = Expr::void().code;
    code.push(if invert {
        Step::If(keep, leave)
    } else {
        Step::If(leave, keep)
    });
    code.push(Step::Drop);
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/internal/discarded_exits.rs"]
mod tests;
