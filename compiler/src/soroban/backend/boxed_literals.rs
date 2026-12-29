//! A boxed signed literal is immutable for the lifetime of a guest frame.
//! Remember its first successful construction and recognise that exact
//! handle at both checked XDR read sites. A different handle still uses
//! the ordinary numeric reader, even if it denotes the same number.
use super::*;
use I::{I32Const as P, I64Const as K, LocalGet as G};

fn literal(pool: &Pool, helper: &Helper, body: &Adapter) -> Option<[i64; 2]> {
    let Helper::Typed(Call {
        op: Op::Literal(text),
        args,
        ret: Ty::I128,
    }) = helper
    else {
        return None;
    };
    let [K(hi), K(lo), I::Call(id)] = body.ops.as_slice() else {
        return None;
    };
    let n = text.parse::<i128>().ok()?;
    (args.is_empty()
        && body.locals == 0
        && body.checks.is_empty()
        && body.dynamic.is_empty()
        && !(-(1i128 << 55)..1i128 << 55).contains(&n)
        && *hi == (n >> 64) as i64
        && *lo == n as i64
        && pool.hosts.get(*id as usize) == Some(&"obj_from_i128_pieces"))
    .then_some([*lo, *hi])
}

// Require the immediate path, the complete boxed tag check, and exactly
// one relocation to NumericRead with the expected length and XDR offset.
// A cold zero global can never match an operand past this tag check.
fn reader(body: &Adapter, part: usize, numeric: u32) -> bool {
    body.locals == 0
        && body.dynamic.is_empty()
        && matches!(body.ops.as_slice(),
            [G(0), K(255), I::I64And, K(11), I::I64Eq, I::If(Block::Result(I64)),
             G(0), K(shift), I::I64ShrS, I::Else,
             G(0), I::I32WrapI64, P(69), I::I32Ne, I::If(Block::Empty),
             I::Unreachable, I::End,
             G(0), K(size), K(offset), I::Call(id), I::End]
                if (*shift, *offset) == [(8, 8), (63, 0)][part]
                    && *size == adapters::u32val(16)
                    && *id == numeric
                    && body.checks == [(body.ops.len() - 2, numeric)])
}

pub(super) fn install(
    pool: &Pool,
    layout: &mut Layout,
    bodies: &mut [Adapter],
    spaces: &[linear::Space],
) {
    if !pool.wide_reads
        || !pool.numeric_reads
        || pool.shared_codec
        || layout.globals.len() >= 128
        || layout.helpers.len() != bodies.len()
        || spaces.iter().any(|s| s.observes_handles)
        || layout.helpers.iter().any(|h| {
            matches!(h, Helper::Typed(Call {
            op: Op::Host(name) | Op::ExplicitHost(name), ..
        }) if name.contains("linear_memory"))
        })
    {
        return;
    }
    let position = |h: Helper| layout.helpers.iter().position(|other| *other == h);
    let (Some(numeric), Some(lo), Some(hi)) = (
        position(Helper::NumericRead),
        position(Helper::Word(Ty::I128, 0)),
        position(Helper::Word(Ty::I128, 1)),
    ) else {
        return;
    };
    if !reader(&bodies[lo], 0, numeric as u32) || !reader(&bodies[hi], 1, numeric as u32) {
        return;
    }
    // Bound the cost on every other boxed read to a single comparison.
    // Count actual repeated call sites, never just a declaration.
    let Some((id, limbs)) = layout
        .helpers
        .iter()
        .zip(bodies.iter())
        .enumerate()
        .filter(|(i, _)| layout.uses[*i] >= 2)
        .filter_map(|(i, (h, body))| literal(pool, h, body).map(|limbs| (i, limbs)))
        .max_by_key(|(i, _)| layout.uses[*i])
    else {
        return;
    };
    let slot = layout.globals.len() as u32;
    layout.globals.push(0);
    let ops = &mut bodies[id].ops;
    let construct = std::mem::take(ops);
    // Publish only after the original host constructor returns. Preserve
    // a failed attempt and never reuse a malformed object word.
    ops.extend([
        I::GlobalGet(slot),
        I::I32WrapI64,
        P(69),
        I::I32Ne,
        I::If(Block::Empty),
    ]);
    ops.extend(construct);
    ops.extend([I::GlobalSet(slot), I::End, I::GlobalGet(slot)]);
    for (i, limb) in [lo, hi].into_iter().zip(limbs) {
        let body = &mut bodies[i];
        let guard = [
            G(0),
            I::GlobalGet(slot),
            I::I64Eq,
            I::If(Block::Result(I64)),
            K(limb),
            I::Else,
        ];
        let at = body.checks[0].0 - 3;
        body.checks[0].0 += guard.len();
        body.ops.splice(at..at, guard);
        body.ops.push(I::End);
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/boxed_literals.rs"]
mod tests;
