//! Compact the locals a method actually uses, after stack, copy and
//! adapter folding. Every method argument keeps its ABI index. No new
//! guest instructions, helper locals or scratch addresses are introduced.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
enum Access {
    Get,
    Set,
    Tee,
}

impl Access {
    fn of(op: &I<'_>) -> Option<(Self, u32)> {
        match *op {
            I::LocalGet(i) => Some((Self::Get, i)),
            I::LocalSet(i) => Some((Self::Set, i)),
            I::LocalTee(i) => Some((Self::Tee, i)),
            _ => None,
        }
    }

    fn encode(self, i: u32) -> I<'static> {
        match self {
            Self::Get => I::LocalGet(i),
            Self::Set => I::LocalSet(i),
            Self::Tee => I::LocalTee(i),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Rename {
    kind: Access,
    slot: u32,
    physical: u32,
}

impl Rename {
    // Check the actual instruction and physical operand before lifting
    // the logical slot, even for byte-identical shared leaf bodies.
    pub(super) fn lift(self, input: &mut wasmparser::OperatorsReader, code: &mut Code) -> Res<()> {
        use wasmparser::Operator as W;
        let Self {
            kind,
            slot,
            physical,
        } = self;
        match (kind, input.read()) {
            (Access::Get, Ok(W::LocalGet { local_index })) if local_index == physical => {
                code.push(Step::Get(slot))
            }
            (Access::Set, Ok(W::LocalSet { local_index })) if local_index == physical => {
                code.push(Step::Set(slot))
            }
            (Access::Tee, Ok(W::LocalTee { local_index })) if local_index == physical => {
                code.extend([Step::Set(slot), Step::Get(slot)])
            }
            _ => return Err("incorrect compacted local instruction".into()),
        }
        Ok(())
    }
}

struct Slots {
    indices: Vec<u32>,
    locals: usize,
}

impl Slots {
    // There is no forward edge into a top-level sequence after a skipped
    // top-level assignment. Otherwise reserve the incoming zero from entry.
    // Pin every slot touched in a loop, including work inside nested arms.
    // The unconditional write is required only for a *later* occupant.
    fn plan(ops: &[I<'_>], argc: usize, logical: usize) -> Self {
        let mut spans = vec![None; logical];
        let mut extra = 0;
        let mut frames = vec![];
        let mut loops = 0usize;
        for (at, op) in ops.iter().enumerate() {
            match op {
                I::Block(_) | I::If(_) | I::Loop(_) => {
                    let cyclic = matches!(op, I::Loop(_));
                    frames.push(cyclic);
                    loops += usize::from(cyclic);
                }
                I::End => {
                    if frames.pop() == Some(true) {
                        loops -= 1;
                    }
                }
                _ => {
                    let Some((kind, slot)) = Access::of(op) else {
                        continue;
                    };
                    let i = slot as usize;
                    if i < argc {
                        continue;
                    }
                    if i >= logical {
                        // Live loop counters and each inline adapter's
                        // scratch suffix stay consecutive. Never combine
                        // these with ordinary caller slots.
                        extra = extra.max(i + 1 - logical);
                        continue;
                    }
                    if loops != 0 {
                        spans[i] = Some((0, ops.len()));
                    } else {
                        let start = if frames.is_empty() && !matches!(kind, Access::Get) {
                            at
                        } else {
                            0
                        };
                        let span = spans[i].get_or_insert((start, at));
                        span.1 = span.1.max(at);
                    }
                }
            }
        }
        let mut order = spans
            .into_iter()
            .enumerate()
            .filter_map(|(i, span)| span.map(|(start, end)| (start, end, i)))
            .collect::<Vec<_>>();
        order.sort_unstable();
        let mut intervals = BTreeSet::<(usize, usize)>::new();
        let mut group = vec![None; logical];
        for (start, end, i) in order {
            let class = if intervals.first().is_some_and(|&(last, _)| last < start) {
                intervals.pop_first().unwrap().1
            } else {
                i
            };
            intervals.insert((end, class));
            group[i] = Some(class);
        }

        // Number classes by smallest logical index, so even a hot local
        // below a LEB boundary can never get a longer immediate.
        let mut first = vec![None; logical];
        let mut next = argc as u32;
        let mut indices = (0..logical as u32).collect::<Vec<_>>();
        for (i, class) in group.into_iter().enumerate() {
            if let Some(class) = class {
                indices[i] = *first[class].get_or_insert_with(|| {
                    let id = next;
                    next += 1;
                    id
                });
            }
        }
        for _ in 0..extra {
            indices.push(next);
            next += 1;
        }
        Self {
            indices,
            locals: next as usize - argc,
        }
    }

    fn physical(&self, id: u32) -> u32 {
        self.indices[id as usize]
    }
}

// Only after coloring do we know that two different source slots
// denote the same i64. Preserve the two logical operations separately.
// An erased conversion or other zero-byte site can separate them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CopyStep {
    Get(u32),
    Set(u32),
    Tee { slot: u32, physical: u32 },
}

impl CopyStep {
    pub(super) fn lift(self, input: &mut wasmparser::OperatorsReader, code: &mut Code) -> Res<()> {
        match self {
            Self::Get(x) => code.push(Step::Get(x)),
            Self::Set(x) => code.push(Step::Set(x)),
            Self::Tee { slot, physical } => {
                if !matches!(input.read(), Ok(wasmparser::Operator::LocalTee {local_index}) if local_index == physical)
                {
                    return Err("incorrect shared slot tee".into());
                }
                code.push(Step::Set(slot));
            }
        }
        Ok(())
    }
}

impl Slots {
    fn copies(
        &self,
        ops: &[I<'_>],
        sites: &[Site],
        argc: usize,
        logical: usize,
    ) -> BTreeMap<usize, CopyStep> {
        // The prologue, scratch suffix and forwarded reads already
        // have dedicated replay rules. All remaining candidates are
        // ordinary, adjacent method-local accesses.
        let aliases = sites
            .iter()
            .filter_map(|s| matches!(s.action, Action::Fold(Fold::Read { .. })).then_some(s.at))
            .collect::<BTreeSet<_>>();
        let same = |a: u32, b: u32| {
            let local = |n| (argc..logical).contains(&(n as usize));
            local(a) && local(b) && self.physical(a) == self.physical(b)
        };
        let mut plan = BTreeMap::new();
        for (at, pair) in ops.windows(2).enumerate() {
            if let [I::LocalGet(a), I::LocalSet(b)] = pair {
                if same(*a, *b) && !aliases.contains(&at) {
                    plan.insert(at, CopyStep::Get(*a));
                    plan.insert(at + 1, CopyStep::Set(*b));
                }
            }
        }
        // The erased pairs may uncover a store followed by a read.
        // Keep the store and forward exactly its value on the stack.
        let mut saved = None;
        for (at, op) in ops.iter().enumerate() {
            if plan.contains_key(&at) {
                continue;
            }
            if let (Some((pos, slot)), I::LocalGet(read)) = (saved, op) {
                if same(slot, *read) && !aliases.contains(&at) {
                    plan.insert(
                        pos,
                        CopyStep::Tee {
                            slot,
                            physical: self.physical(slot),
                        },
                    );
                    plan.insert(at, CopyStep::Get(*read));
                }
            }
            saved = match op {
                I::LocalSet(slot) => Some((at, *slot)),
                _ => None,
            };
        }
        plan
    }
}

// Keep positions in instruction units until the declaration vector and
// every variable-width local index are final. Only then publish offsets.
#[derive(Default)]
pub(super) struct Emitter(Vec<I<'static>>);

impl Emitter {
    pub(super) fn position(&self) -> usize {
        self.0.len()
    }
    pub(super) fn instruction(&mut self, op: &I<'static>) -> &mut Self {
        self.0.push(op.clone());
        self
    }

    pub(super) fn finish(
        self,
        argc: usize,
        logical: usize,
        sites: Vec<Site>,
    ) -> (w::Function, Vec<Site>) {
        let slots = Slots::plan(&self.0, argc, logical);
        let copies = slots.copies(&self.0, &sites, argc, logical);
        let mut body = w::Function::new_with_locals_types(vec![I64; slots.locals]);
        let mut mapped = Vec::with_capacity(sites.len());
        let mut prior = sites.into_iter().peekable();
        for (at, mut op) in self.0.into_iter().enumerate() {
            let mut alias = false;
            // An erased site can share its offset with a later instruction.
            while prior.peek().is_some_and(|s| s.at == at) {
                let mut site = prior.next().unwrap();
                site.at = body.byte_len();
                match &mut site.action {
                    Action::Fold(Fold::Read { source, .. }) => {
                        *source = slots.physical(*source);
                        alias = true;
                    }
                    Action::Propagate { slot, .. }
                    | Action::Frame { first: slot, .. }
                    | Action::Adapter {
                        address:
                            Some(Address {
                                counter: Some(slot),
                                ..
                            }),
                        ..
                    } => {
                        *slot = slots.physical(*slot);
                    }
                    _ => {}
                }
                mapped.push(site);
            }
            if let Some(&step) = copies.get(&at) {
                mapped.push(Site {
                    at: body.byte_len(),
                    action: Action::Copy(step),
                });
                if let CopyStep::Tee { physical, .. } = step {
                    body.instruction(&I::LocalTee(physical));
                }
                continue;
            }
            if let Some((kind, slot)) = Access::of(&op) {
                let physical = slots.physical(slot);
                // Alias reads already have a logical replay site. Scratch
                // instructions are consumed by the existing loop template.
                if !alias && (slot as usize) < logical && slot != physical {
                    mapped.push(Site {
                        at: body.byte_len(),
                        action: Action::Local(Rename {
                            kind,
                            slot,
                            physical,
                        }),
                    });
                }
                op = kind.encode(physical);
            }
            body.instruction(&op);
        }
        debug_assert!(prior.next().is_none());
        (body, mapped)
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/local_slots.rs"]
mod tests;
