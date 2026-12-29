//! A typed host adapter sometimes stores its reply, validates a single
//! tag and returns the same word. If the module already has exactly that
//! unary validator, issue the import from the original call site and
//! pass its result to the validator. Both paths execute two calls and
//! perform the same validation, even on a malformed host reply.
use super::*;
use I::{I64Const, LocalGet as Get, LocalSet as Set};

pub(super) fn encoded(ops: &[I<'_>]) -> Vec<u8> {
    let mut bytes = vec![];
    for op in ops {
        op.encode(&mut bytes);
    }
    bytes
}

// Key by exact instructions, not the helper name or a source type.
// In particular this excludes fallible probes, conversions, object
// accesses, optional branches and anything that mutates the reply.
fn guard(ops: &[I<'_>], slot: u32) -> Option<Vec<u8>> {
    let [Get(a), test @ .., I::If(Block::Empty), I::Unreachable, I::End, Get(b)] = ops else {
        return None;
    };
    if *a != slot
        || *b != slot
        || !matches!(
            test,
            [I::I32WrapI64, I::I32Const(_), I::I32Ne]
                | [I64Const(_), I::I64GtU | I::I64Ne]
                | [I64Const(_), I::I64And, I64Const(_), I::I64Ne]
        )
    {
        return None;
    }
    Some(encoded(test))
}

struct Split<'a> {
    prefix: &'a [I<'static>],
    checker: usize,
    tail: &'a [I<'static>],
}

impl Adapter {
    fn plain_frame(&self, n: u32) -> bool {
        self.locals == n && self.dynamic.is_empty() && self.checks.is_empty()
    }

    fn split_host(
        &self,
        argc: usize,
        imports: u32,
        uses: usize,
        checks: &BTreeMap<Vec<u8>, usize>,
    ) -> Option<Split<'_>> {
        if !self.plain_frame(1) {
            return None;
        }
        let (args, tail) = self.ops.split_at_checked(argc)?;
        if !args
            .iter()
            .enumerate()
            .all(|(i, op)| matches!(op,Get(n) if *n as usize==i))
        {
            return None;
        }
        // The only optional operand is a static field or storage key.
        // Keep every argument on the operand stack in the original order.
        let k = usize::from(matches!(tail.first(), Some(I64Const(_))));
        let [I::Call(host), Set(saved), suffix @ ..] = &tail[k..] else {
            return None;
        };
        if *host >= imports || *saved as usize != argc {
            return None;
        }
        let test = guard(suffix, *saved)?;
        let checker = *checks.get(&test)?;
        let prefix = &tail[..=k];

        // An inline checker operand can only shrink after final relocation.
        // Charge at most one extra byte per site's enclosing body length.
        // The old function has at least 14 fixed bytes for its signature,
        // length, one local, tee, if/unreachable/end, final get and end.
        let head = encoded(prefix).len();
        let check = encoded(&[I::Call(imports + checker as u32)]).len();
        let saved = 14 + 2 * argc + head + test.len();
        // Old set/get becomes tee and the function end adds one op, so
        // ops.len() is exact. Protocol 30 prices one removed function at
        // just over seven instructions, as in ordinary inline templates.
        if uses.saturating_mul(head + check - 1) > saved
            || uses.saturating_mul(prefix.len()) > self.ops.len() + 7
        {
            return None;
        }
        Some(Split {
            prefix,
            checker,
            tail: &[],
        })
    }
}

impl Layout {
    fn validators(&self, adapters: &[Adapter]) -> BTreeMap<Vec<u8>, usize> {
        let mut checks = BTreeMap::new();
        for (index, &id) in self.retained.iter().enumerate() {
            let adapter = &adapters[id];
            if self.helpers[id].argc() == 1 && adapter.plain_frame(0) {
                if let Some(test) = guard(&adapter.ops, 0) {
                    checks.insert(test, index);
                }
            }
        }
        checks
    }

    // Emit a short sign test directly after a retained limb accessor.
    // At four uses, the twelve extra instructions still cost less to
    // store than the six-instruction body and one function entry.
    fn split_sign<'a>(&self, adapter: &'a Adapter, uses: usize) -> Option<Split<'a>> {
        let [(1, word)] = adapter.checks.as_slice() else {
            return None;
        };
        if uses > 4
            || adapter.locals != 0
            || !adapter.dynamic.is_empty()
            || !matches!(adapter.ops.as_slice(),[Get(0),I::Call(id),I64Const(0),I::I64GeS|I::I64LtS,I::I64ExtendI32U] if id==word)
        {
            return None;
        }
        let Binding::Call(target) = self.bindings[*word as usize] else {
            return None;
        };
        let checker = target.checked_sub(self.imports)? as usize;
        matches!(self.helpers[self.retained[checker]], Helper::Word(..)).then_some(Split {
            prefix: &[],
            checker,
            tail: &adapter.ops[2..],
        })
    }

    pub(in crate::soroban::backend) fn share_host_checks(&mut self, adapters: &[Adapter]) -> bool {
        let checks = self.validators(adapters);
        let mut keep = vec![];
        let mut numbers = vec![];
        let mut replacements = vec![];
        for (&id, uses) in self.retained.iter().zip(self.physical_uses()) {
            let split = adapters[id]
                .split_host(self.helpers[id].argc(), self.imports, uses, &checks)
                .or_else(|| self.split_sign(&adapters[id], uses));
            numbers.push(self.imports + keep.len() as u32);
            if split.is_none() {
                keep.push(id)
            }
            replacements.push(split);
        }

        // The targets are bare validators or retained limb decoders,
        // neither of which can itself split. Allocate all new numbers
        // first, including forward and backward references.
        let mut table = vec![];
        for (index, split) in replacements.into_iter().enumerate() {
            let binding = if let Some(split) = split {
                let mut ops = split.prefix.to_vec();
                ops.push(I::Call(numbers[split.checker]));
                ops.extend_from_slice(split.tail);
                self.templates.push(Template {
                    bytes: encoded(&ops),
                    ops,
                });
                Binding::Inline(self.templates.len() - 1)
            } else {
                Binding::Call(numbers[index])
            };
            table.push(binding);
        }
        self.retarget(keep, &table)
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/host_checks.rs"]
mod tests;
