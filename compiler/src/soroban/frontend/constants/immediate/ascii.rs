//! A byte predicate, case conversion or escape width always extracts
//! bits 32..40 itself. Feeding it the wider immediate is equivalent to
//! casting first. Checked conversions and object-backed inputs stay live.
use super::*;
use Step::{Get, Set};

#[cfg(test)]
#[path = "../../../../../tests/internal/ascii_inputs.rs"]
mod tests;

fn from(step: &Step) -> Option<&Ty> {
    match step {
        Step::Call(Call {
            op: Op::IntCast,
            args,
            ret: Ty::U8,
        }) if matches!(args.as_slice(), [t] if small(t)) => Some(&args[0]),
        _ => None,
    }
}

pub(super) fn rewrite(
    code: &mut Code,
    types: &[Ty],
    reads: &[u32],
    writes: &mut [u32],
    argc: usize,
) {
    if !code.iter().any(|s| {
        matches!(
            s,
            Step::Call(Call {
                op: Op::Bits(BitOp::Ascii(_)),
                ..
            })
        )
    }) {
        return;
    }
    let mut iter = std::mem::take(code).into_iter().peekable();
    while let Some(mut step) = iter.next() {
        if let Step::Call(Call {
            op: Op::Bits(BitOp::Ascii(_)),
            args,
            ..
        }) = &mut step
        {
            let mut end = code.len();
            let unary = args.len() == 1;
            // Inspect the last operand first. A bare local read is the
            // only expression we cross while finding the first operand.
            for arg in args.iter_mut().rev() {
                if *arg != Ty::U8 || end == 0 {
                    break;
                }
                let last = end - 1;
                if let Some(t) = from(&code[last]) {
                    *arg = t.clone();
                    code.remove(last);
                    end = last;
                }
                let [prefix @ .., Get(id)] = &code[..end] else {
                    break;
                };
                end -= 1;
                let i = *id as usize;
                let overwritten = unary && matches!(iter.peek(),Some(Set(to)) if to==id);
                if *arg != Ty::U8
                    || i < argc
                    || types[i] != Ty::U8
                    || (!overwritten && (reads[i] != 1 || writes[i] != 1))
                {
                    continue;
                }
                // The only consumer of this snapshot reads it here.
                // On the binary path x and y may have been saved in
                // order. Moving a single Get past the other Get is safe.
                let at = prefix.len()
                    - usize::from(
                        !unary && matches!(prefix.last(), Some(Get(_))) && end + 1 == code.len(),
                    );
                let [.., Get(source), cast, Set(target)] = &prefix[..at] else {
                    continue;
                };
                let Some(t) = from(cast) else { continue };
                if target == id
                    && types[*source as usize] == *t
                    && !prefix[at..].contains(&Get(*id))
                {
                    *arg = t.clone();
                    code[end] = Get(*source);
                    code.drain(at - 3..at);
                    writes[i] -= 1;
                    end -= 3;
                }
            }
        }
        code.push(step);
    }
}
