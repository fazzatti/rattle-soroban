//! Inline adapters after redirects and code sharing. Check stack order and
//! local lifetimes before replacing a call. The memory profile also allows
//! a bounded increase in code size to remove repeated adapter functions.
use super::*;
use w::Encode;

mod frames;
mod host_checks;
mod literals;

pub(super) struct Template {
    ops: Vec<I<'static>>,
    pub(super) bytes: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Predicate {
    pub(super) uses: usize,
    pub(super) assertions: usize,
    template: Option<usize>,
    guard: Option<usize>,
}

impl Adapter {
    // In this exact shape the only operation after the native predicate
    // widens i32 to i64. A consuming if would undo that conversion. Match
    // actual instructions, including operand order and signedness. Never
    // infer this from a source operator or the return type alone.
    fn predicate(&self, helper: &Helper) -> Option<(Template, Template)> {
        if !matches!(helper, Helper::Typed(call) if call.args.len() == 2 && call.ret == Ty::Bool)
            || self.locals != 0
            || !self.dynamic.is_empty()
            || !self.checks.is_empty()
        {
            return None;
        }
        let [I::LocalGet(0), I::LocalGet(1), op, I::I64ExtendI32U] = self.ops.as_slice() else {
            return None;
        };
        // If the only consumer is a discarded assertion, trap on the
        // complementary native predicate. The ordinary version remains
        // available for if expressions on the same source operator.
        let inverse = match op {
            I::I64Eq => I::I64Ne,
            I::I64Ne => I::I64Eq,
            I::I64LtS => I::I64GeS,
            I::I64LtU => I::I64GeU,
            I::I64LeS => I::I64GtS,
            I::I64LeU => I::I64GtU,
            I::I64GtS => I::I64LeS,
            I::I64GtU => I::I64LeU,
            I::I64GeS => I::I64LtS,
            I::I64GeU => I::I64LtU,
            _ => return None,
        };
        let template = |ops: Vec<I<'static>>| {
            let mut bytes = Vec::new();
            for op in &ops {
                op.encode(&mut bytes);
            }
            Template { ops, bytes }
        };
        Some((
            template(vec![op.clone()]),
            template(vec![inverse, I::If(Block::Empty), I::Unreachable, I::End]),
        ))
    }

    fn template(&self, arity: usize, uses: usize) -> Option<Template> {
        if self.locals != 0 || !self.dynamic.is_empty() || !self.checks.is_empty() {
            return None;
        }
        let prefix = self.ops.get(..arity)?;
        for (i, op) in prefix.iter().enumerate() {
            if !matches!(op, I::LocalGet(j) if *j as usize == i) {
                return None;
            }
        }
        let tail = &self.ops[arity..];
        if tail.is_empty() {
            return None;
        }
        // Only straight-line instructions and the checked-trap idiom.
        // There are no local reads, nonlocal branches or early returns
        // here. Calls have fixed import numbers, even after relocation.
        let mut bytes = Vec::new();
        for (i, op) in tail.iter().enumerate() {
            match op {
                I::Call(_)
                | I::I64Const(_)
                | I::I32Const(_)
                | I::I32WrapI64
                | I::I64ExtendI32U
                | I::I64ExtendI32S
                | I::I32Eqz
                | I::I32Eq
                | I::I32Ne
                | I::I64Eqz
                | I::I64Eq
                | I::I64Ne
                | I::I64LtU
                | I::I64LtS
                | I::I64LeU
                | I::I64LeS
                | I::I64GeU
                | I::I64GeS
                | I::I64GtU
                | I::I64GtS
                | I::I64And
                | I::I64Or
                | I::I64Xor
                | I::I64Shl
                | I::I64ShrU
                | I::I64ShrS
                | I::I64Load(_)
                | I::I64Add
                | I::I64Sub => {}
                I::If(Block::Empty) if matches!(tail[i + 1..], [I::Unreachable, I::End, ..]) => {}
                I::Unreachable if matches!(tail[..i], [.., I::If(Block::Empty)]) => {}
                I::End if matches!(tail[..i], [.., I::Unreachable]) => {}
                _ => return None,
            }
            op.encode(&mut bytes);
        }
        // A call needs at least two bytes. Out of line we also need
        // the type index, body length, locals header, arguments and end.
        // In protocol 30 one function (47464 / 128) costs slightly more
        // in rent than seven instructions (7 * 6457 / 128), excluding its
        // own instruction stream. Allow at most seven extra instructions.
        if uses * bytes.len() > uses * 2 + 4 + 2 * arity + bytes.len()
            || uses * tail.len() > uses + arity + tail.len() + 1 + 7
        {
            return None;
        }
        Some(Template {
            ops: tail.to_vec(),
            bytes,
        })
    }
}

impl Layout {
    pub(super) fn prepare_predicates(&mut self, adapters: &[Adapter]) {
        // Use the same physical occurrence counts as ordinary inlining.
        // Drop only direct conditional uses. References from other
        // adapters and uses that still need an i64 remain in the count.
        // A pure comparator with zero remaining uses is always eligible
        // for ordinary inlining and leaves no body in the guest.
        let mut removed = 0;
        for (&id, sites) in &mut self.predicates {
            if let Some((test, guard)) = adapters[id].predicate(&self.helpers[id]) {
                self.uses[id] -= sites.uses + sites.assertions;
                if sites.uses > 0 {
                    sites.template = Some(self.templates.len());
                    self.templates.push(test);
                }
                if sites.assertions > 0 {
                    removed += sites.assertions;
                    sites.guard = Some(self.templates.len());
                    self.templates.push(guard);
                }
            }
        }
        if removed > 0 {
            let helper = Helper::Typed(assertion());
            let id = self.helpers.iter().position(|h| h == &helper).unwrap();
            self.uses[id] -= removed;
        }
    }

    pub(super) fn guard(&self, id: usize) -> Option<Binding> {
        self.predicates.get(&id)?.guard.map(Binding::Inline)
    }

    pub(super) fn predicate(&self, id: usize) -> Option<Binding> {
        self.predicates.get(&id)?.template.map(Binding::Inline)
    }

    pub(super) fn expand(&self, binding: Binding) -> impl Iterator<Item = I<'static>> + '_ {
        let empty: &[I<'static>] = &[];
        let (single, rest) = match binding {
            Binding::Identity => (None, empty),
            Binding::Call(id) => (Some(I::Call(id)), empty),
            Binding::Constant(n) => (Some(I::I64Const(n)), empty),
            Binding::Inline(id) => (None, self.templates[id].ops.as_slice()),
        };
        single.into_iter().chain(rest.iter().cloned())
    }

    fn physical_uses(&self) -> Vec<usize> {
        // Include calls through all redirected and coalesced aliases.
        // Obsolete call sites can only make the bound conservative.
        let mut uses = vec![0usize; self.retained.len()];
        for (&binding, count) in self.bindings.iter().zip(&self.uses) {
            if let Binding::Call(id) = binding {
                if let Some(index) = id.checked_sub(self.imports) {
                    uses[index as usize] += count;
                }
            }
        }
        uses
    }

    pub(super) fn inline(&mut self, adapters: &[Adapter]) -> bool {
        let uses = self.physical_uses();
        let mut keep = vec![];
        let mut table = vec![];
        for (&id, n) in self.retained.iter().zip(uses) {
            let helper = &self.helpers[id];
            let template = match helper {
                Helper::ArrayInput | Helper::Page => None,
                Helper::Buffer(c) if linear::allocates(c) => None,
                _ => adapters[id].template(helper.argc(), n),
            };
            table.push(if let Some(t) = template {
                self.templates.push(t);
                Binding::Inline(self.templates.len() - 1)
            } else {
                keep.push(id);
                Binding::Call(self.imports + keep.len() as u32 - 1)
            });
        }
        self.retarget(keep, &table)
    }

    fn retarget(&mut self, keep: Vec<usize>, table: &[Binding]) -> bool {
        if keep.len() == self.retained.len() {
            return false;
        }
        self.retained = keep;
        for binding in &mut self.bindings {
            if let Binding::Call(index) = binding {
                if let Some(i) = index.checked_sub(self.imports) {
                    *binding = table[i as usize];
                }
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/inline.rs"]
mod tests;
