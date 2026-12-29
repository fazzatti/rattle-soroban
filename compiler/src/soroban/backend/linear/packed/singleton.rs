//! A fresh SDK map with one insertion and one checked lookup can keep
//! both scalar lanes in a private word. No other read may see that word.
use super::*;

// Calls are interned by signature within a method. Count every use of a
// map, even on another branch. Only straight-line uses can match below.
fn touches(step: &Step, slot: u32) -> bool {
    match step {
        Step::Get(i) | Step::Set(i) => *i == slot,
        Step::Call(c) => c
            .args
            .iter()
            .chain([&c.ret])
            .any(|t| matches!(t, Ty::Map(..))),
        Step::Block(b) => b.iter().any(|s| touches(s, slot)),
        Step::If(a, b) => a.iter().chain(b).any(|s| touches(s, slot)),
        Step::While(..) | Step::Bounded(..) | Step::Invoke(_) => true,
        _ => false,
    }
}

// Neither argument expression may consume the receiver beneath it.
// All producers, including checked calls, still run in source order.
fn operands(code: &[Step], count: usize) -> bool {
    let mut depth = 0;
    for step in code {
        match step {
            Step::Get(_) => depth += 1,
            Step::Call(c) if depth >= c.args.len() => depth = depth - c.args.len() + 1,
            _ => return false,
        }
    }
    depth == count
}

pub(super) fn candidate(m: &Method, sig: &Signature) -> Option<[Call; 3]> {
    let mut maps = m
        .locals
        .iter()
        .enumerate()
        .filter_map(|(slot, ty)| match ty {
            Ty::Map(k, v) => Some((slot, ty, k.as_ref(), v.as_ref())),
            _ => None,
        });
    let (slot, map, k, v) = maps.next()?;
    if maps.next().is_some()
        || slot < sig.args.len()
        || matches!(sig.ret, Ty::Map(..))
        || !scalar(k)
        || !scalar(v)
    {
        return None;
    }
    let sites: Vec<_> = m
        .code
        .iter()
        .enumerate()
        .filter_map(|(i, s)| touches(s, slot as u32).then_some(i))
        .collect();
    let &[new, save, first, put, update, second, read] = sites.as_slice() else {
        return None;
    };
    let slot = slot as u32;
    if save != new + 1
        || update != put + 1
        || m.code[save] != Step::Set(slot)
        || m.code[update] != Step::Set(slot)
        || m.code[first] != Step::Get(slot)
        || m.code[second] != Step::Get(slot)
        || !operands(&m.code[first + 1..put], 2)
        || !operands(&m.code[second + 1..read], 1)
    {
        return None;
    }
    let calls = [
        Call {
            op: Op::Host("map_new".into()),
            args: vec![],
            ret: map.clone(),
        },
        Call {
            op: Op::Host("map_put".into()),
            args: vec![map.clone(), k.clone(), v.clone()],
            ret: map.clone(),
        },
        Call {
            op: Op::Optional(Optional::Lookup("map_get".into(), v.clone())),
            args: vec![map.clone(), k.clone()],
            ret: Ty::Option(Box::new(v.clone())),
        },
    ];
    [new, put, read]
        .into_iter()
        .zip(&calls)
        .all(|(i, c)| matches!(&m.code[i], Step::Call(actual) if actual == c))
        .then_some(calls)
}

pub(super) fn emit(body: &mut Body<'_>, c: &Call) -> bool {
    const HIGH: i64 = !0xffff_ffff;
    // The empty placeholder feeds only the first put. Store the key in
    // bits 0..31 and the value in bits 32..63. A checked hit restores the
    // original SDK tag. Comparing the key bits also covers signed extrema.
    match (&c.op, c.args.as_slice()) {
        (Op::Host(name), []) if name == "map_new" => body.ops(&[K(0)]),
        (Op::Host(name), [Ty::Map(..), key, value]) if name == "map_put" => {
            body.check(1, key);
            body.check(2, value);
            body.ops(&[G(1)]);
            if *key != Ty::Bool {
                body.ops(&[K(32), I::I64ShrU]);
            }
            body.ops(&[G(2)]);
            if *value == Ty::Bool {
                body.ops(&[K(32), I::I64Shl]);
            } else {
                body.ops(&[K(HIGH), I::I64And]);
            }
            body.ops(&[I::I64Or]);
        }
        (Op::Optional(Optional::Lookup(name, value)), [Ty::Map(..), key]) if name == "map_get" => {
            body.check(1, key);
            body.ops(&[G(0), I::I32WrapI64, G(1)]);
            if *key != Ty::Bool {
                body.ops(&[K(32), I::I64ShrU]);
            }
            body.ops(&[I::I32WrapI64, I::I32Eq, I::If(Block::Result(I64)), G(0)]);
            if *value == Ty::Bool {
                body.ops(&[K(32), I::I64ShrU]);
            } else {
                body.ops(&[K(HIGH), I::I64And, K(value.tag().unwrap()), I::I64Or]);
            }
            body.ops(&[I::Else, K(2), I::End]);
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
#[path = "../../../../../tests/internal/singleton.rs"]
mod tests;
