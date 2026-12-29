//! Repeated, valid symbol literals can share the first immutable object
//! while a frame is active. Only exact validated ranges emitted by the
//! direct or XDR constructors qualify. The slots live after all private
//! caches and before relocated arguments, in an already required page.
use super::*;
use I::{I32Const as P, I64Const as K};

const LIMIT: usize = 12;

fn direct(pool: &Pool, (ptr, len): (i64, i64)) -> bool {
    let offset = (ptr as u64 >> 32) as usize;
    let n = (len as u64 >> 32) as usize;
    if !(10..=32).contains(&n) || ptr != adapters::u32val(offset) || len != adapters::u32val(n) {
        return false;
    }
    pool.data
        .get(offset..offset.saturating_add(n))
        .is_some_and(|bytes| {
            pool.offsets.get(bytes) == Some(&offset)
                && bytes
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
        })
}

pub(super) fn reserve(
    pool: &Pool,
    layout: &Layout,
    bodies: &mut [Adapter],
    spaces: &[linear::Space],
    start: usize,
    total: usize,
) -> usize {
    if (pool.symbols.is_empty() && !pool.hosts.contains(&"symbol_new_from_linear_memory"))
        || spaces.iter().any(|s| s.observes_handles)
        || bodies.iter().any(|b| !b.dynamic.is_empty())
        || layout.helpers.iter().any(|h| {
            matches!(h, Helper::Typed(Call{
            op:Op::Host(name)|Op::ExplicitHost(name), ..}) if name.contains("linear_memory"))
        })
        || !start.is_multiple_of(8)
        || total > 65536 - 8
    {
        return 0;
    }
    let mut uses = BTreeMap::<(i64, i64), usize>::new();
    let mut sites = BTreeMap::new();
    for (id, b) in bodies.iter().enumerate() {
        for (at, ops) in b.ops.windows(3).enumerate() {
            let [K(offset), K(len), I::Call(first)] = ops else {
                continue;
            };
            let key = (*offset, *len);
            let span = match pool.hosts.get(*first as usize).copied() {
                Some("symbol_new_from_linear_memory") if direct(pool, key) => 3,
                Some("bytes_new_from_linear_memory")
                    if pool.symbols.contains(&key)
                        && matches!(b.ops.get(at+3), Some(I::Call(read))
                      if pool.hosts.get(*read as usize)==Some(&"deserialize_from_bytes")) =>
                {
                    4
                }
                _ => continue,
            };
            if b.checks
                .iter()
                .any(|&(pc, _)| (at..at + span).contains(&pc))
            {
                continue;
            }
            let n = uses.entry(key).or_default();
            *n = n.saturating_add(layout.uses[id]);
            sites.insert((id, at), (key, span));
        }
    }
    let mut repeated = uses.into_iter().filter(|&(_, n)| n > 1).collect::<Vec<_>>();
    repeated.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    let slots: BTreeMap<_, _> = repeated
        .into_iter()
        .take(LIMIT.min((65536 - total) / 8))
        .enumerate()
        .map(|(i, (key, _))| {
            (
                key,
                w::MemArg {
                    offset: (start + 8 * i) as u64,
                    align: 3,
                    memory_index: 0,
                },
            )
        })
        .collect();
    // Backward edits leave every pending instruction position intact.
    for ((id, at), (key, span)) in sites.into_iter().rev() {
        let Some(&slot) = slots.get(&key) else {
            continue;
        };
        let b = &mut bodies[id];
        let before = [P(0), I::I64Load(slot), I::I64Eqz, I::If(Block::Empty), P(0)];
        let after = [I::I64Store(slot), I::End, P(0), I::I64Load(slot)];
        for (pc, _) in &mut b.checks {
            if *pc >= at + span {
                *pc += before.len() + after.len();
            }
        }
        b.ops.splice(at + span..at + span, after);
        b.ops.splice(at..at, before);
    }
    slots.len() * 8
}

#[cfg(test)]
#[path = "../../../tests/internal/symbol_slots.rs"]
mod tests;
