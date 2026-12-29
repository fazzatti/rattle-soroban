//! A closed Rust enum is a discriminant followed by the active variant's
//! fields. Keep each construction in a disjoint frame slot. In particular
//! a Box<Self> can retain an earlier slot even after the owner is moved.
use super::*;

fn carrier(t: &Ty, owner: &Ty) -> bool {
    t == owner || matches!(t, Ty::Boxed(inner) if **inner == *owner)
}

fn ordinary(t: &Ty) -> bool {
    word(t) || t == &Ty::Void || matches!(t, Ty::Tuple(fields) if fields.iter().all(word))
}

fn wide(defs: &Defs, ty: &Ty) -> bool {
    defs.enum_layout(ty).is_some_and(|layout| {
        !layout.scalar
            && layout.cases.values().any(|v| v.fields.len() >= 2)
            && layout.cases.values().flat_map(|v| &v.fields).all(|(_, f)| {
                let t = f.at(ty);
                word(&t) || matches!(t, Ty::Boxed(inner) if *inner == *ty)
            })
    })
}

// A projection always uses an ordinal on the original owner. It still
// checks the actual active variant's length at runtime. A Box is only a
// typed identity. No descriptor may reach a host call or an SDK aggregate.
fn classify(defs: &Defs, ty: &Ty, call: &Call) -> Option<bool> {
    let args = call.args.as_slice();
    if ordinary(&call.ret) && args.iter().all(ordinary) {
        return Some(false);
    }
    let layout = defs.enum_layout(ty)?;
    match (&call.op, args) {
        (Op::Pack(keys), [Ty::U32, rest @ ..])
            if keys.is_empty()
                && call.ret == *ty
                && layout.cases.values().any(|v| {
                    v.fields
                        .iter()
                        .map(|(_, f)| f.at(ty))
                        .eq(rest.iter().cloned())
                }) =>
        {
            Some(true)
        }
        (Op::Field(key), [t]) if t == ty => {
            let i = key.parse::<usize>().ok()?;
            let matched = if i == 0 {
                call.ret == Ty::U32
            } else {
                layout.cases.values().any(|v| {
                    v.fields
                        .get(i - 1)
                        .is_some_and(|(_, f)| f.at(ty) == call.ret)
                })
            };
            matched.then_some(true)
        }
        (Op::Representation, [t]) if carrier(t, ty) && carrier(&call.ret, ty) => Some(false),
        _ => None,
    }
}

impl Plan<'_> {
    // Reject repeated activations, including a diamond of private calls:
    // a second instance of the same constructor might overwrite a live box.
    // Different public roots execute in independent contract frames.
    fn once(&self, component: &[usize], names: &BTreeMap<&str, usize>) -> bool {
        for &root in component {
            let mut live = vec![root];
            let mut seen = BTreeSet::new();
            while let Some(id) = live.pop() {
                if !seen.insert(id) || self.uses[id].repeats {
                    return false;
                }
                for name in &self.uses[id].invokes {
                    let Some(&callee) = names.get(name) else {
                        return false;
                    };
                    live.push(callee);
                }
            }
        }
        true
    }

    fn local_enum(
        &self,
        component: &[usize],
        owner: &Ty,
        spaces: &mut [Space],
        cursor: &mut usize,
    ) -> Option<()> {
        let p = self.program;
        let mut next = *cursor;
        let mut pending = Vec::new();
        for &id in component {
            let method = &p.methods[id];
            let sig = &p.defs.functions[&method.name];
            let space = &spaces[id];
            if space.observes_handles
                || !space.offsets.is_empty()
                || !space.records.is_empty()
                || !space.prepared.is_empty()
                || space.enabled
                || !sig
                    .args
                    .iter()
                    .map(|(_, t)| t)
                    .chain([&sig.ret])
                    .all(|t| ordinary(t) || (!sig.public && carrier(t, owner)))
                || !method
                    .locals
                    .iter()
                    .all(|t| ordinary(t) || carrier(t, owner))
            {
                return None;
            }
            let mut calls = BTreeSet::new();
            let mut slots = VecDeque::new();
            for &call in &self.uses[id].calls {
                if !classify(&p.defs, owner, call)? {
                    continue;
                }
                if matches!(call.op, Op::Pack(_)) {
                    let count = call.args.len();
                    if count > 65536usize.saturating_sub(next) / 8 {
                        return None;
                    }
                    slots.push_back((next, count));
                    next += count * 8;
                }
                calls.insert(call.clone());
            }
            pending.push((id, calls, slots));
        }
        // Install all producers and consumers together, or none at all.
        for (id, calls, slots) in pending {
            spaces[id].records = calls;
            spaces[id].offsets = slots;
            spaces[id].bytes = next;
        }
        *cursor = next;
        Some(())
    }

    pub(super) fn enums(&self, spaces: &mut [Space], cursor: &mut usize) {
        let p = self.program;
        let owners: Vec<_> = self
            .uses
            .iter()
            .enumerate()
            .filter_map(|(id, u)| {
                let call = u
                    .calls
                    .iter()
                    .find(|c| matches!(c.op, Op::Pack(_)) && wide(&p.defs, &c.ret))?;
                Some((id, &call.ret))
            })
            .collect();
        if owners.is_empty() {
            return;
        }
        let (edges, _) = p.handle_graph();
        let names: BTreeMap<_, _> = p
            .methods
            .iter()
            .enumerate()
            .map(|(i, m)| (m.name.as_str(), i))
            .collect();
        let mut seen = BTreeSet::new();
        for (seed, owner) in owners {
            if !seen.insert(seed) {
                continue;
            }
            let mut component = vec![seed];
            let mut i = 0;
            while i < component.len() {
                for &other in &edges[component[i]] {
                    if seen.insert(other) {
                        component.push(other);
                    }
                }
                i += 1;
            }
            if self.once(&component, &names) {
                self.local_enum(&component, owner, spaces, cursor);
            }
        }
    }
}

impl Layout {
    // Private constructor sites already have unique, non-repeating slots.
    // For a few small variants, move those same disjoint words to globals
    // so a scalar method can skip allocating an entire 64 KiB page. Bound
    // both the number of comparisons per access and the instance overhead.
    pub(in crate::soroban::backend) fn register_enums(
        &mut self,
        defs: &Defs,
        spaces: &mut [Space],
    ) {
        let producer = |s: &Space| {
            s.records
                .iter()
                .any(|c| matches!(c.op, Op::Pack(_)) && wide(defs, &c.ret))
        };
        let mut slots = Vec::new();
        let mut words = 0;
        for space in spaces.iter().filter(|s| producer(s)) {
            for &(offset, n) in &space.offsets {
                if slots.len() == 8 || words + n > 24 {
                    return;
                }
                slots.push((((n as i64) << 32) | offset as i64, words as u32));
                words += n;
            }
        }
        if slots.is_empty() {
            return;
        }
        for space in spaces.iter_mut().filter(|s| producer(s)) {
            space.in_globals = true;
            space.bytes = 0;
        }
        self.enum_slots = slots;
        self.globals.resize(words, 0);
    }
}

impl Body<'_> {
    pub(in crate::soroban::backend::linear) fn enum_register_access(&mut self, c: &Call) -> bool {
        if self.layout.enum_slots.is_empty() {
            return false;
        }
        let (ptr, field) = match &c.op {
            Op::Pack(_) if wide(self.defs, &c.ret) => (c.args.len() as u32, None),
            Op::Field(key) if wide(self.defs, &c.args[0]) => (0, Some(key.parse::<u32>().unwrap())),
            _ => return false,
        };
        let ops = &mut self.code.ops;
        let mut count = 0;
        for &(descriptor, base) in &self.layout.enum_slots {
            let n = (descriptor >> 32) as u32;
            if field.map_or(ptr != n, |index| index >= n) {
                continue;
            }
            ops.extend([G(ptr), K(descriptor), I::I64Eq, I::If(Block::Result(I64))]);
            if let Some(index) = field {
                ops.push(I::GlobalGet(base + index));
            } else {
                for id in 0..ptr {
                    ops.extend([G(id), I::GlobalSet(base + id)]);
                }
                ops.push(G(ptr));
            }
            ops.push(I::Else);
            count += 1;
        }
        // An unknown descriptor or a field absent from the active
        // variant must trap, even if an adjacent slot has enough words.
        ops.push(I::Unreachable);
        ops.extend(std::iter::repeat_n(I::End, count));
        true
    }
}

#[cfg(test)]
#[path = "../../../../../tests/internal/enum_frames.rs"]
mod tests;
