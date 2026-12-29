//! Remember immutable two-word vectors across interleaved key families.
//! The index selects a candidate. Both complete arguments must match,
//! even when tags share a suffix or object handles differ by a high bit.
//! Only the constructor result is reused. No ledger contents are stored.
use super::*;

const COUNT: usize = 16;
pub(super) const SIZE: usize = 32 * COUNT;

pub(super) fn install(
    body: &mut Adapter,
    hosts: &[&str],
    start: usize,
    base: usize,
    total: usize,
) -> bool {
    if total > 65536 - SIZE
        || base > total
        || body.locals != 0
        || !body.dynamic.is_empty()
        || !body.checks.is_empty()
    {
        return false;
    }
    // Reuse the existing proof of separation, field order and alignment
    // for the bulk constructor. Reject an already transformed adapter.
    let mut bulk = body.ops.clone();
    if bulk.len() != 9 {
        return false;
    }
    reuse_pair(&Helper::Vector(2), hosts, &mut bulk, start, base);
    let [K(_), K(n), I::Call(id)] = bulk.as_slice() else {
        return false;
    };
    let slot = |word: u64| w::MemArg {
        offset: 8 * word,
        align: 3,
        memory_index: 0,
    };
    body.locals = 1;
    let ops = &mut body.ops;
    ops.clear();
    // Use part of an immediate symbol and part of a u32 or handle.
    // A collision only replaces a whole entry. Each row has 3 aligned
    // words and 8 bytes padding so index arithmetic is one shift.
    ops.extend([
        G(0),
        K(8),
        I::I64ShrU,
        G(1),
        K(32),
        I::I64ShrU,
        I::I64Xor,
        K((COUNT - 1) as i64),
        I::I64And,
        K(5),
        I::I64Shl,
        K(base as i64),
        I::I64Add,
        I::LocalTee(2),
        I::I32WrapI64,
        I::I64Load(slot(2)),
        I::I64Eqz,
    ]);
    for i in 0..2 {
        ops.extend([
            G(2),
            I::I32WrapI64,
            I::I64Load(slot(i)),
            G(i as u32),
            I::I64Ne,
            I::I32Or,
        ]);
    }
    ops.extend([
        I::If(Block::Empty),
        G(2),
        I::I32WrapI64,
        K(0),
        I::I64Store(slot(2)),
    ]);
    for i in 0..2 {
        ops.extend([G(2), I::I32WrapI64, G(i as u32), I::I64Store(slot(i))]);
    }
    ops.extend([
        G(2),
        I::I32WrapI64,
        G(2),
        K(32),
        I::I64Shl,
        K(4),
        I::I64Or,
        K(*n),
        I::Call(*id),
        I::I64Store(slot(2)),
        I::End,
        G(2),
        I::I32WrapI64,
        I::I64Load(slot(2)),
    ]);
    true
}

#[cfg(test)]
#[path = "../../../../tests/internal/indexed_pairs.rs"]
mod tests;
