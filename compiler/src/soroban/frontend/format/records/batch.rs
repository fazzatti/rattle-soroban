//! Retain the original decode order independently of placeholder order.
//! Only local copies and the exact observed SDK conversions can lie
//! between these reads. The original bindings remain in place for any
//! later uses. A failed match leaves the evaluation order untouched.
use super::*;

pub(super) fn plan(
    before: &[Step],
    call: &Call,
    fields: &[DebugField],
    out: u32,
) -> Option<(usize, Code)> {
    let mut at = before.len().checked_sub(fields.len())?;
    let mut operands = Vec::new();
    for step in &before[at..] {
        let Step::Get(slot) = step else { return None };
        operands.push(*slot);
    }
    let mut args = call.args.clone();
    let mut fields = fields.to_vec();
    let mut pending: BTreeSet<_> = (0..fields.len())
        .filter(|i| matches!(fields[*i], DebugField::Arguments { .. }))
        .collect();
    let mut writes = BTreeSet::new();
    let mut order = pending.len();
    while !pending.is_empty() {
        let (read, write, conversion) = match &before[..at] {
            [.., Step::Get(read), Step::Set(write)] => (*read, *write, None),
            [.., Step::Get(read), Step::Call(c), Step::Set(write)]
                if matches!(c.op, Op::Check | Op::Convert) =>
            {
                (*read, *write, Some(c))
            }
            _ => return None,
        };
        if write == out || read == out || !writes.insert(write) {
            return None;
        }
        let mut observed = false;
        for (i, slot) in operands.iter_mut().enumerate() {
            if *slot != write {
                continue;
            }
            if let Some(decode) = conversion {
                // A repeated local has one checked decode. A second
                // conversion from the same raw value is a separate read.
                if !pending.remove(&i) || decode.ret != args[i] {
                    return None;
                }
                fields[i] = DebugField::Arguments {
                    order,
                    ty: decode.ret.clone(),
                };
                args[i] = decode.args[0].clone();
                observed = true;
            }
            *slot = read;
        }
        if conversion.is_some() {
            if !observed {
                return None;
            }
            order -= 1;
            at -= 3;
        } else {
            at -= 2;
        }
    }
    let mut moved: Code = operands.into_iter().map(Step::Get).collect();
    moved.push(Step::Call(Call {
        op: Op::Render(Render::AuthLists(fields)),
        args,
        ret: call.ret.clone(),
    }));
    moved.push(Step::Set(out));
    Some((at, moved))
}
