//! Forward reads through a direct local copy while its source still
//! contains the copied word. Remove a direct copy only if there is
//! no reader anywhere in the rewritten method, including back edges.
use super::*;

#[derive(Default, Clone, Copy)]
struct Slot {
    written: usize,
    source: Option<(u32, usize)>,
}

struct Flow<'a> {
    types: &'a [Ty],
    slots: Vec<Slot>,
    read: Vec<bool>,
    targets: Vec<u32>,
    // Sources bound in a nested sequence never reach a sibling or exit.
    // New stamps, on the other hand, invalidate earlier snapshots.
    bound: Vec<usize>,
    stamp: usize,
}

impl Flow<'_> {
    fn block(&mut self, code: &[Step], fence: usize) {
        let entry = self.bound.len();
        let mut last = None;
        for op in code {
            match op {
                Step::Get(n) => {
                    let mut id = *n;
                    let slot = self.slots[id as usize];
                    if let Some((from, when)) = slot.source {
                        if slot.written >= fence && self.slots[from as usize].written == when {
                            id = from;
                        }
                    }
                    self.read[id as usize] = true;
                    self.targets.push(id);
                    last = Some(id);
                    continue;
                }
                Step::Set(id) => {
                    let dest = *id as usize;
                    self.stamp += 1;
                    let mut slot = Slot {
                        written: self.stamp,
                        source: None,
                    };
                    if let Some(from) = last {
                        let index = from as usize;
                        // Keep the LEB width at or below that of the destination.
                        let width = |i: u32| (i | 1).ilog2() / 7;
                        if dest != index
                            && self.types[dest] == self.types[index]
                            && width(from) <= width(*id)
                        {
                            slot.source = Some((from, self.slots[index].written));
                            self.bound.push(dest);
                        }
                    }
                    self.slots[dest] = slot;
                }
                Step::If(a, b) => {
                    self.block(a, fence);
                    self.block(b, fence);
                }
                Step::Block(body) => self.block(body, fence),
                Step::Bounded(test, body, _) => {
                    // A later iteration may observe the preceding body's
                    // writes. Require a fresh assignment in each part.
                    self.block(test, self.stamp + 1);
                    self.block(body, self.stamp + 1);
                }
                _ => {}
            }
            last = None;
        }
        for slot in self.bound.drain(entry..) {
            self.slots[slot].source = None;
        }
    }
}

// A scalar literal in range is a pure, host-free immediate. This
// includes values emitted through shared constant-returning functions.
// Preserve every other call, even a checked operation with no readers.
fn disposable(value: Option<&Step>) -> bool {
    matches!(value, Some(Step::Get(_)))
        || matches!(value, Some(Step::Call(c)) if immediate::literal(c).is_some())
}

// The first If has already made the decision needed by the second.
// A checked Some either traps or produces a non-Void word, and a
// literal None is always Void. Keep the *whole* producer including
// its guard, every assignment and both continuations. No response
// moves across another, and live reads after the join see the same
// saved option. SDK Some(Val) may forward Void instead, and local
// discriminated pairs have different rules.
fn join_option(code: &mut Code, yes: &mut Code, no: &mut Code) -> bool {
    let [.., Step::If(present, missing), Step::Set(dst), Step::Get(src), Step::Call(test)] =
        code.as_mut_slice()
    else {
        return false;
    };
    let ([Ty::Option(inner)], Some(Step::Call(wrap)), [Step::Call(none)]) =
        (test.args.as_slice(), present.last(), missing.as_slice())
    else {
        return false;
    };
    if dst != src
        || test.op != Op::IsSome
        || test.ret != Ty::Bool
        || **inner == Ty::Val
        || wrap.op != Op::Wrap
        || wrap.args.as_slice() != std::slice::from_ref(inner.as_ref())
        || wrap.ret != test.args[0]
        || !matches!(&none.op,Op::Literal(k) if k=="0")
        || none.ret != wrap.ret
        || !none.args.is_empty()
    {
        return false;
    }
    present.push(Step::Set(*dst));
    present.append(yes);
    missing.push(Step::Set(*dst));
    missing.append(no);
    code.truncate(code.len() - 3);
    true
}

// Removing these pairs before stack folding also exposes a store
// immediately followed by a read of the same slot.
fn discard(code: &mut Code, read: &[bool], targets: &mut std::vec::IntoIter<u32>) {
    for mut op in std::mem::take(code) {
        match &mut op {
            Step::Get(i) => {
                // Rewrite all accesses to a slot or none. A remaining
                // read still needs the original assignment, and a partial
                // change might split a local.tee into a store and a load.
                let target = targets.next().unwrap();
                if !read[*i as usize] {
                    *i = target;
                }
            }
            Step::Drop if disposable(code.last()) => {
                code.pop();
                continue;
            }
            Step::Set(i) if !read[*i as usize] && disposable(code.last()) => {
                code.pop();
                continue;
            }
            Step::Block(block) => discard(block, read, targets),
            Step::If(a, b) | Step::Bounded(a, b, _) => {
                discard(a, read, targets);
                discard(b, read, targets);
            }
            _ => {}
        }
        if let Step::If(yes, no) = &mut op {
            if join_option(code, yes, no) {
                continue;
            }
        }
        code.push(op);
    }
}

// Invoked only on non-inductive regions without While loops.
pub(super) fn route(method: &mut Method, argc: usize) {
    let mut flow = Flow {
        read: vec![false; method.locals.len()],
        targets: vec![],
        types: &method.locals,
        slots: vec![Slot::default(); method.locals.len()],
        bound: Vec::new(),
        stamp: 0,
    };
    flow.read[..argc].fill(true);
    flow.block(&method.code, 0);
    discard(&mut method.code, &flow.read, &mut flow.targets.into_iter());
}

#[cfg(test)]
#[path = "../../../../tests/internal/forward.rs"]
mod tests;
