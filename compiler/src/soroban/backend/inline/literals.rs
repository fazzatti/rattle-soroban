//! Replace repeated calls returning a constant with a mix of immediates
//! and immutable globals. A global is compact at each use, but even an
//! unrelated entry point pays for it when the host instantiates the VM.
use super::*;

// Bound the extra serialized bytes per inlined value, charging every
// reference for replacing even a two-byte call. The old body also
// occupies a signature index, length, local count and end opcode.
const MAX_EXTRA: usize = 24;

fn candidate(adapter: &Adapter, arity: usize, uses: usize) -> Option<(usize, i64)> {
    let [I::I64Const(value)] = adapter.ops.as_slice() else {
        return None;
    };
    if arity != 0
        || adapter.locals != 0
        || !adapter.dynamic.is_empty()
        || !adapter.checks.is_empty()
    {
        return None;
    }
    let mut bytes = Vec::new();
    adapter.ops[0].encode(&mut bytes);
    let extra = (bytes.len() - 2)
        .saturating_mul(uses)
        .saturating_sub(bytes.len() + 4);
    Some((extra, *value))
}

impl Layout {
    pub(in crate::soroban::backend) fn place_literals(&mut self, adapters: &[Adapter]) -> bool {
        let mut choices = Vec::new();
        for (&id, uses) in self.retained.iter().zip(self.physical_uses()) {
            if let Some((extra, value)) = candidate(&adapters[id], self.helpers[id].argc(), uses) {
                choices.push((extra, id, value));
            }
        }
        choices.sort_unstable();
        // Host 30.0.1 charges 7,556/128 CPU per function and 10,711/128
        // per global at instantiation. Removing three functions can pay
        // for two globals even on a path that never reads either one.
        // Keep every global index in one unsigned LEB byte.
        let eligible = choices.partition_point(|(extra, ..)| *extra <= MAX_EXTRA);
        let direct = eligible.min(choices.len().div_ceil(3));
        if direct == 0 {
            return false;
        }
        let shared = (2 * direct)
            .min(128 - self.globals.len())
            .min(choices.len() - direct);
        let mut replacements = BTreeMap::new();
        for &(_, id, value) in &choices[..direct] {
            replacements.insert(id, Binding::Constant(value));
        }
        // Give the globals to the words that would cost the most bytes
        // to inline. Keep the intervening adapters callable.
        for &(_, id, value) in &choices[choices.len() - shared..] {
            let op = I::GlobalGet(self.globals.len() as u32);
            self.globals.push(value);
            let mut bytes = Vec::new();
            op.encode(&mut bytes);
            let index = self.templates.len();
            self.templates.push(Template {
                ops: vec![op],
                bytes,
            });
            replacements.insert(id, Binding::Inline(index));
        }
        let mut keep = vec![];
        let mut table = vec![];
        for &id in &self.retained {
            table.push(replacements.get(&id).copied().unwrap_or_else(|| {
                keep.push(id);
                Binding::Call(self.imports + keep.len() as u32 - 1)
            }));
        }
        self.retarget(keep, &table)
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/literals.rs"]
mod tests;
