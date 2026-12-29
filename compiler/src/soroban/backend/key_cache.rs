//! A frame may read and then write the same tagged key in different
//! methods. Remember one immutable two-word constructor result, never a
//! ledger value or the result of a ledger operation. Equal raw arguments
//! identify the same immutable objects for the lifetime of this invocation.
//! Soroban gives each contract frame fresh, initially zeroed guest memory.
mod closed;
mod established;
mod indexed;
mod projections;

use super::*;
use adapters::u32val;
use I::{I32Const as P, I64Const as K, LocalGet as G};

const SIZE: usize = 24;

impl Body<'_> {
    // Some events publish precisely the two fields just written to a
    // storage row. Send them through the same immutable map constructor.
    // Match field names, types and order, excluding all optional words.
    pub(super) fn event_map(&mut self, event: &Event, fields: &[u32]) -> bool {
        if fields.len() != 2 {
            return false;
        }
        let Some(id) = self.layout.helpers.iter().position(|h| {
            let Helper::Typed(Call {
                op: Op::Pack(names),
                args,
                ret: ty @ Ty::Named(name),
            }) = h
            else {
                return false;
            };
            names.len() == 2
                && args.len() == 2
                && matches!(self.defs.types.get(name), Some(Data::Struct(_)))
                && self.defs.storage.values().any(|slot| slot.value == *ty)
                && names.iter().zip(args).zip(fields).all(|((key, t), &i)| {
                    let (field, member) = &event.fields[i as usize];
                    key == field && t == member && empty::required(t)
                })
        }) else {
            return false;
        };
        self.layout.event_maps.insert(id);
        self.ops(&[G(fields[0]), G(fields[1])]);
        self.invoke(self.layout.helpers[id].clone());
        true
    }
}

// On a miss, remember writes the two arguments in order before constructing
// the object. A synchronous bulk constructor can read those same words.
// Match its entire body after import redirection. In particular, a record
// whose fields were sorted into a different order must keep both stores.
fn reuse_pair(
    helper: &Helper,
    hosts: &[&str],
    ops: &mut Vec<I<'static>>,
    start: usize,
    base: usize,
) {
    let [P(first), G(0), I::I64Store(a), P(second), G(1), I::I64Store(b), keys @ .., K(pos), K(count), I::Call(id)] =
        ops.as_mut_slice()
    else {
        return;
    };
    let src = *first as u32 as usize;
    if base < start
        || !base.is_multiple_of(8)
        || !src.is_multiple_of(8)
        || start.saturating_sub(src) < 16
        || *second as u32 as usize != src + 8
        || [a, b]
            .iter()
            .any(|m| (m.memory_index, m.align, m.offset) != (0, 3, 0))
        || *pos != u32val(src)
        || *count != u32val(2)
    {
        return;
    }
    match (helper, keys, hosts.get(*id as usize).copied()) {
        (Helper::Vector(2), [], Some("vec_new_from_linear_memory")) => {}
        (
            Helper::Typed(Call {
                op: Op::Pack(_), ..
            }),
            [K(key)],
            Some("map_new_from_linear_memory" | "sparse_map_new_from_linear_memory"),
        ) => {
            // The two immutable (offset, length) descriptors must be
            // disjoint from both the old scratch words and the cache.
            let table = (*key as u64 >> 32) as usize;
            if *key != u32val(table) || start.saturating_sub(table) < 16 || table.abs_diff(src) < 16
            {
                return;
            }
        }
        _ => return,
    }
    *pos = u32val(base);
    ops.drain(..6);
}

fn remember(body: &mut Adapter, base: usize) {
    let slot = |i: usize| w::MemArg {
        offset: (base + i * 8) as u64,
        align: 3,
        memory_index: 0,
    };
    // A real host map or vector can never be the all-zero Bool word.
    let construct = std::mem::take(&mut body.ops);
    let ops = &mut body.ops;
    ops.extend([P(0), I::I64Load(slot(2)), I::I64Eqz]);
    for i in 0..2 {
        ops.extend([P(0), I::I64Load(slot(i)), G(i as u32), I::I64Ne, I::I32Or]);
    }
    ops.push(I::If(Block::Empty));
    for i in 0..2 {
        ops.extend([P(0), G(i as u32), I::I64Store(slot(i))]);
    }
    ops.push(P(0));
    ops.extend(construct);
    ops.extend([I::I64Store(slot(2)), I::End, P(0), I::I64Load(slot(2))]);
}

// Guest globals are private to one Wasm instance, like its linear memory.
// Remember only a fully constructed immutable vector. The tag and payload
// are compared independently, including all object handle bits. A zero
// result is reserved for the initial miss, even for the input (0, 0).
pub(super) fn remember_short(body: &mut Adapter) {
    let construct = std::mem::take(&mut body.ops);
    let ops = &mut body.ops;
    ops.extend([I::GlobalGet(2), I::I64Eqz]);
    for i in 0..2 {
        ops.extend([I::GlobalGet(i), G(i), I::I64Ne, I::I32Or]);
    }
    ops.push(I::If(Block::Empty));
    ops.extend(construct);
    ops.extend([
        I::GlobalSet(2),
        G(0),
        I::GlobalSet(0),
        G(1),
        I::GlobalSet(1),
        I::End,
        I::GlobalGet(2),
    ]);
}

// Finish any import changes before retaining the original key instructions.
pub(super) fn optimize(
    program: &Program,
    layout: &mut Layout,
    pool: &mut Pool,
    adapters: &mut [Adapter],
    spaces: &[linear::Space],
    start: usize,
    total: usize,
) -> usize {
    if spaces.iter().any(|s| s.observes_handles) {
        return 0;
    }
    established::install(program, layout, &pool.hosts, adapters, spaces);
    let extra = projections::reserve(program, layout, pool, adapters, start, total);
    extra
        + reserve(
            &program.defs,
            layout,
            &pool.hosts,
            adapters,
            spaces,
            start + extra,
            total + extra,
        )
}

// Restrict the cost to single-payload key families with both access
// directions. The tag and the complete payload participate in comparisons.
// Each distinct record constructor owns its own slot, even for equal types.
pub(super) fn reserve(
    defs: &Defs,
    layout: &mut Layout,
    hosts: &[&str],
    adapters: &mut [Adapter],
    spaces: &[linear::Space],
    start: usize,
    total: usize,
) -> usize {
    if spaces.iter().any(|s| s.observes_handles) {
        return 0;
    }
    let mut access = BTreeMap::<_, u8>::new();
    for h in &layout.helpers {
        let (Helper::Keyed(c) | Helper::Buffer(c) | Helper::Typed(c)) = h else {
            continue;
        };
        let Op::Storage(key, op) = &c.op else {
            continue;
        };
        let slot = &defs.storage[key];
        if matches!(slot.layout, KeyLayout::Tagged(_)) && slot.keys.len() == 1 {
            *access.entry(key).or_default() |= match op.as_str() {
                "lookup" | "get" | "get_or" => 1,
                "set" => 2,
                _ => 0,
            };
        }
    }
    let payloads: BTreeSet<_> = access
        .iter()
        .filter(|(_, mode)| **mode == 3)
        .map(|(name, _)| &defs.storage[*name].keys[0])
        .collect();
    // An alternating read/write across several tags quickly evicts a
    // one-entry cache. The larger table is only used on an existing page.
    // Require three recurring tags with scalar payloads. The full key
    // includes the payload word, so the tags may use different types.
    // A boxed tuple is often reconstructed at the next call site and
    // has a different handle even if its elements compare equal.
    let alternating = access
        .iter()
        .filter(|(key, mode)| {
            **mode == 3
                && matches!(
                    defs.storage[**key].keys[..],
                    [Ty::Address | Ty::U32 | Ty::Symbol]
                )
        })
        .count()
        >= 3
        && !layout.helpers.iter().any(|h| {
            matches!(h, Helper::Typed(Call{
            op:Op::Host(name)|Op::ExplicitHost(name), ..}) if name.contains("linear_memory"))
        });
    let mut extra = 0;
    for (id, (helper, body)) in layout.helpers.iter().zip(adapters).enumerate() {
        let eligible = match helper {
            Helper::Vector(2) => !payloads.is_empty(),
            Helper::Typed(Call {
                op: Op::Pack(names),
                args,
                ret: t @ Ty::Named(name),
            }) => {
                names.len() == 2
                    && args.len() == 2
                    && (payloads.contains(t) || layout.event_maps.contains(&id))
                    && matches!(defs.types.get(name), Some(Data::Struct(_)))
            }
            _ => false,
        };
        if eligible
            && body.checks.is_empty()
            && body.dynamic.is_empty()
            && total + extra + SIZE <= 65536
        {
            if matches!(helper, Helper::Vector(2)) && !layout.page_views.is_empty() {
                // page::install finalizes both variants of this constructor.
                // One cache works before and after the first page is grown.
                debug_assert!(layout.globals.is_empty());
                layout.globals.extend([0; 3]);
                layout.key_globals = true;
                continue;
            }
            if alternating
                && matches!(helper, Helper::Vector(2))
                && indexed::install(body, hosts, start, start + extra, total + extra)
            {
                if layout.memory_goal {
                    layout.key_bulk = Some(body.ops.clone());
                }
                extra += indexed::SIZE;
                continue;
            }
            if matches!(helper, Helper::Vector(2)) && layout.memory_goal {
                // The later page plan can replace the memory cache with
                // globals. Save the original stores before reuse_pair.
                layout.key_bulk = Some(body.ops.clone());
            }
            reuse_pair(helper, hosts, &mut body.ops, start, start + extra);
            remember(body, start + extra);
            extra += SIZE;
        }
    }
    extra
}

#[cfg(test)]
#[path = "../../../tests/internal/key_cache.rs"]
mod tests;
