//! Discard local copies, exact identities and already folded constants.
//! No conditions, allocations or traps are speculated or reordered.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Fold {
    // set x; get x. The store has no subsequent reader.
    Pass(u32),
    // Get(from), an optional unary word identity, then Set(to) or Drop.
    // A live destination uses the stable source pinned by copies().
    Transfer {
        from: u32,
        helper: Option<usize>,
        to: Option<u32>,
    },
    // A logical read of slot is one physical local.get of source.
    Read {
        slot: u32,
        source: u32,
    },
    // A nullary constant immediately discarded.
    Constant(usize),
    // As above, but the value was assigned to an unread slot.
    Store {
        id: usize,
        slot: u32,
    },
    // A dead store consumes its operand.
    Pop(u32),
}

#[derive(Default, Clone)]
struct Slot {
    unread: usize,
    writes: usize,
    incoming: bool,
    cyclic: bool,
    // An alias always points directly at the original unmodified word.
    source: Option<u32>,
    pinned: bool,
}

#[derive(Default)]
pub(super) struct Reads {
    slots: Vec<Slot>,
    argc: usize,
}

impl Layout {
    // This is a property of the final physical binding. For example,
    // Check(Val) can vanish, but a tag validator must still run. A
    // private allocation would have an extra physical argument.
    pub(super) fn identity_call(&self, id: usize) -> Option<&Call> {
        let helper = self.helpers.get(id)?;
        let (Helper::Typed(call) | Helper::Buffer(call)) = helper else {
            return None;
        };
        (call.args.len() == 1
            && helper.argc() == 1
            && self.bindings.get(id) == Some(&Binding::Identity))
        .then_some(call)
    }

    pub(super) fn identity(&self, space: &linear::Space, call: &Call) -> Option<usize> {
        let helper = space.helper(call);
        let id = self.helpers.iter().position(|h| h == &helper)?;
        self.identity_call(id).map(|_| id)
    }
}

impl Labels {
    // Reads::take accounts for each logical use, including reads fused
    // into a tuple. Record an alias only when emitting a physical load.
    pub(super) fn local_get(&mut self, slot: u32, at: usize) -> I<'static> {
        if let Some(source) = self.reads.slots[slot as usize].source {
            self.sites.push(Site {
                at,
                action: Action::Fold(Fold::Read { slot, source }),
            });
            I::LocalGet(source)
        } else {
            I::LocalGet(slot)
        }
    }
}

impl Reads {
    pub(super) fn search_slots(method: &Method, argc: usize) -> Res<BTreeSet<u32>> {
        if !method.locals.iter().skip(argc).any(|t| *t == Ty::U64) {
            return Ok(BTreeSet::new());
        }
        let mut counts = Self::default();
        counts.slots.resize_with(method.locals.len(), Slot::default);
        counts.count(&method.code, false)?;
        Ok(counts
            .slots
            .iter()
            .enumerate()
            .skip(argc)
            .filter(|(id, slot)| {
                method.locals[*id] == Ty::U64 && slot.writes == 1 && slot.unread == 2
            })
            .map(|(id, _)| id as u32)
            .collect())
    }

    pub(super) fn new(
        method: &Method,
        argc: usize,
        public: bool,
        identity: impl Fn(&Call) -> Option<usize>,
    ) -> Res<Self> {
        let mut value = Self {
            slots: vec![Slot::default(); method.locals.len()],
            argc,
        };
        value.count(&method.code, false)?;
        value.copies(&method.code, public, identity);
        Ok(value)
    }

    fn count(&mut self, code: &Code, cyclic: bool) -> Res<()> {
        for step in code {
            match step {
                Step::Get(s) | Step::Set(s) if *s as usize >= self.slots.len() => {
                    return Err(format!("invalid generated Wasm: undeclared local {s}"));
                }
                Step::Get(s) => {
                    let slot = &mut self.slots[*s as usize];
                    slot.incoming |= slot.writes == 0;
                    slot.unread += 1;
                    slot.cyclic |= cyclic;
                }
                Step::Set(s) => self.slots[*s as usize].writes += 1,
                Step::If(a, b) => {
                    self.count(a, cyclic)?;
                    self.count(b, cyclic)?;
                }
                Step::Block(inner) => self.count(inner, cyclic)?,
                Step::While(a, b) | Step::Bounded(a, b, _) => {
                    // A lexical read before an assignment can still
                    // observe that assignment through the back edge.
                    self.count(a, true)?;
                    self.count(b, true)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn copies(&mut self, code: &Code, public: bool, identity: impl Fn(&Call) -> Option<usize>) {
        // Every candidate is initialized unconditionally in the outer
        // sequence. All nested assignments and back edges counted above
        // still participate in the single-write and incoming-read checks.
        let mut ready: Vec<_> = self
            .slots
            .iter()
            .enumerate()
            .map(|(i, slot)| !public && i < self.argc && slot.writes == 0)
            .collect();
        for (at, step) in code.iter().enumerate() {
            let Step::Set(to) = step else { continue };
            let dest = *to as usize;
            if self.slots[dest].writes != 1 {
                continue;
            }
            // A sole adjacent reader already needs no physical slot.
            // Don't materialize it just to forward another assignment.
            // The check on a public parameter has its own earlier read.
            let users = 1 + usize::from(dest < self.argc);
            if self.slots[dest].unread == users
                && matches!(code.get(at + 1), Some(Step::Get(x)) if x == to)
            {
                continue;
            }
            if dest < self.argc {
                // Public argument checks write back the validated word.
                // Only their exact prologue positions allow this exception.
                ready[dest] = public
                    && at == 3 * dest + 2
                    && matches!(&code[..at], [.., Step::Get(x), Step::Call(Call { op: Op::Check, .. })] if x == to);
                continue;
            }
            if self.slots[dest].incoming {
                continue;
            }
            let source = match &code[..at] {
                [.., Step::Get(from)] => Some(from),
                [.., Step::Get(from), Step::Call(call)] if identity(call).is_some() => Some(from),
                _ => None,
            };
            if let Some(from) = source {
                let source = self.slots[*from as usize].source.unwrap_or(*from);
                // An encoded local index occupies one byte per seven bits.
                // Repeated reads must never use more bytes than before.
                let width = |n: u32| (n | 1).ilog2() / 7;
                if ready[*from as usize] && width(source) <= width(*to) {
                    self.slots[dest].source = Some(source);
                    // Its new readers are not lexical reads of this slot.
                    self.slots[source as usize].pinned = true;
                }
            }
            ready[dest] = true;
        }
    }

    // Do not consume the first half of a removable copy as a local.tee
    // for the preceding store. Its source still needs its physical slot.
    pub(super) fn next<'a>(&self, step: &Step, rest: &'a [Step]) -> Option<&'a Step> {
        match (step, rest) {
            (
                Step::Set(_),
                [Step::Get(_), Step::Set(to), ..]
                | [Step::Get(_), Step::Call(_), Step::Set(to), ..],
            ) if self.slots[*to as usize].source.is_some() => None,
            _ => rest.first(),
        }
    }

    pub(super) fn unused(&self, slot: u32) -> bool {
        self.slots[slot as usize].unread == 0
    }

    pub(super) fn take(&mut self, slot: u32) -> bool {
        let state = &mut self.slots[slot as usize];
        if state.cyclic || state.pinned {
            return false;
        }
        state.unread -= 1;
        state.unread == 0
    }

    pub(super) fn local(
        &mut self,
        step: &Step,
        rest: &[Step],
        identity: impl Fn(&Call) -> Option<usize>,
    ) -> Option<Fold> {
        match step {
            Step::Get(x) => {
                self.take(*x);
                // A live destination still needs the ordinary copy proof.
                // On failure keep the source read (including alias reads)
                // and the complete original adapter.
                let helper = match rest {
                    [Step::Call(call), Step::Drop | Step::Set(_), ..] => identity(call),
                    _ => None,
                };
                let to = match rest.get(usize::from(helper.is_some())) {
                    Some(Step::Drop) => None,
                    Some(Step::Set(y))
                        if x == y
                            || self.slots[*y as usize].source.is_some()
                            || (helper.is_some() && self.unused(*y)) =>
                    {
                        Some(*y)
                    }
                    _ => return None,
                };
                Some(Fold::Transfer {
                    from: *x,
                    helper,
                    to,
                })
            }
            Step::Set(x) if matches!(self.next(step,rest), Some(Step::Get(y)) if x == y) => {
                // Even a repeated pair needs no slot if the *only*
                // lexical read always immediately follows the sole store.
                // No other iteration or branch can observe that store.
                let s = &self.slots[*x as usize];
                let repeated_pair = *x as usize >= self.argc
                    && s.cyclic
                    && s.writes == 1
                    && s.unread == 1
                    && !s.incoming
                    && !s.pinned;
                (repeated_pair || self.take(*x)).then_some(Fold::Pass(*x))
            }
            Step::Set(x) if self.unused(*x) => Some(Fold::Pop(*x)),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/moves.rs"]
mod tests;
