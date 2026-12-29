//! Two adjacent, identical, pure sentinel checks pass through the same
//! word. The first either traps or establishes the exact predicate of
//! the second. Keep both typed calls in the proof, even across zero-byte
//! sites. A forwarded Val and a checked Option have different adapters.
use super::*;
use I::{I64Const as K, LocalGet as G};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sentinel {
    Void,
    Error,
}

fn kind(a: &Adapter) -> Option<Sentinel> {
    if a.locals != 0 || !a.dynamic.is_empty() || !a.checks.is_empty() {
        return None;
    }
    let [head @ .., I::I64Eq, I::If(Block::Empty), I::Unreachable, I::End, G(0)] = a.ops.as_slice()
    else {
        return None;
    };
    match head {
        [G(0), K(2)] => Some(Sentinel::Void),
        [G(0), K(255), I::I64And, K(3)] => Some(Sentinel::Error),
        _ => None,
    }
}

impl Layout {
    pub(super) fn sentinels(&mut self, adapters: &[Adapter]) {
        for (helper, adapter) in self.helpers.iter().zip(adapters) {
            if let Helper::Typed(c) = helper {
                if c.args.len() == 1 && matches!(c.op, Op::Wrap | Op::Unwrap) {
                    if let Some(test) = kind(adapter) {
                        self.sentinels.insert(c.clone(), test);
                    }
                }
            }
        }
        // Keep the logical uses for replay, but inline the first actual
        // test when it is now the only use. Guarded projections start with a
        // slot read, so they cannot be counted again by this subtraction.
        for ((id, previous), count) in std::mem::take(&mut self.rechecks) {
            if self.repeated(&[Step::Call(previous)], id).is_some() {
                self.uses[id] -= count;
            }
        }
    }

    pub(super) fn repeated(&self, code: &[Step], id: usize) -> Option<&Call> {
        let Helper::Typed(c) = self.helpers.get(id)? else {
            return None;
        };
        let test = self.sentinels.get(c)?;
        let Step::Call(last) = code.last()? else {
            return None;
        };
        (self.sentinels.get(last) == Some(test) && c.args == std::slice::from_ref(&last.ret))
            .then_some(c)
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/sentinels.rs"]
mod tests;
