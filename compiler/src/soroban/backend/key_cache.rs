//! A frame may read and then write the same tagged key in different
//! methods. Remember one immutable two-word constructor result, never a
//! ledger value or the result of a ledger operation. Equal raw arguments
//! identify the same immutable objects for the lifetime of this invocation.
//! Soroban gives each contract frame fresh, initially zeroed guest memory.
use super::*;
use I::{I32Const as P, LocalGet as G};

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

// Restrict the cost to single-payload key families with both access
// directions. The tag and the complete payload participate in comparisons.
// Each distinct record constructor owns its own slot, even for equal types.
pub(super) fn reserve(
    defs: &Defs,
    layout: &Layout,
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
            remember(body, start + extra);
            extra += SIZE;
        }
    }
    extra
}

#[cfg(test)]
#[path = "../../../tests/internal/key_cache.rs"]
mod tests;
