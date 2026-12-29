//! Place an adapter inside its caller. The operand stack
//! already contains the argument words. Save them in reverse order,
//! then trim redundant moves. Use the temporary slots only for this
//! occurrence. An enclosing loop's counters precede these slots.
use super::*;

// Each retained function costs memory on every invocation, even if the
// only path to it is a different export. In the memory profile allow
// a small amount of duplicate code for common guards and storage calls.
// Keep the same frame checks, relocation protection and replay sites.
const REPEATED_BUDGET: usize = 1536;
const PER_ADAPTER: usize = 192;

fn repeatable(helper: &Helper, uses: usize) -> bool {
    (2..=6).contains(&uses)
        && matches!(
            helper,
            Helper::Typed(Call {
                op: Op::Guard(Some(_), _) | Op::Storage(..),
                ..
            }) | Helper::Keyed(Call {
                op: Op::Storage(..),
                ..
            })
        )
}

// Few-use tag checks, sentinel projections and scalar operations also
// pay the fixed function cost on unrelated invocations. Copy the checked
// instructions themselves, never synthesize a comparison or unchecked
// arithmetic from the source operator. A wide path with a return or a
// scratch address remains ineligible under the ordinary frame checks.
fn repeated_value(helper: &Helper, uses: usize) -> bool {
    if !(2..=6).contains(&uses) {
        return false;
    }
    let Helper::Typed(c) = helper else {
        return matches!(helper, Helper::Ceiling(_));
    };
    match (&c.op, c.args.as_slice(), &c.ret) {
        (Op::Check, [t], out) => t == out,
        (Op::IsSome | Op::Unwrap | Op::UnwrapError, [Ty::Option(_) | Ty::Result(..)], _)
        | (Op::Or, [Ty::Option(_) | Ty::Result(..), _], _)
        | (Op::Bits(BitOp::Sign { .. }), [_], Ty::Bool) => true,
        (Op::Arithmetic(op), [a, b], Ty::Bool) if a == b => {
            matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=")
        }
        (Op::Arithmetic(op), [a, b], Ty::U32) if *a == Ty::U32 && a == b => {
            matches!(op.as_str(), "+" | "-")
        }
        _ => false,
    }
}

impl Adapter {
    // The call bound includes only functions with a final binding in
    // this pass. Never confuse an import with a logical helper index.
    fn frame(&self, arity: usize, call_bound: u32) -> Option<Template> {
        if arity > 4
            || self.locals > 8
            || self.ops.len() > 96
            || !self.dynamic.is_empty()
            || !self.checks.is_empty()
        {
            return None;
        }
        // A fresh Wasm call would zero every nonparameter. The same
        // scratch space may already have served another call or trip.
        // Require a dominating assignment before each read. For now
        // only a top-level write can discharge that obligation.
        let mut defined = vec![false; arity + self.locals as usize];
        defined[..arity].fill(true);
        let mut depth = 0u32;
        for op in &self.ops {
            match op {
                I::LocalGet(i) => {
                    if !defined[*i as usize] {
                        return None;
                    }
                }
                I::LocalSet(i) | I::LocalTee(i) => {
                    if depth == 0 {
                        defined[*i as usize] = true
                    }
                }
                I::If(_) => depth += 1,
                I::End => depth = depth.checked_sub(1)?,
                I::Else if depth > 0 => {}
                I::Call(index) if *index < call_bound => {}
                I::GlobalGet(_)
                | I::Unreachable
                | I::Drop
                | I::Select
                | I::I32Const(_)
                | I::I64Const(_)
                | I::I32WrapI64
                | I::I64ExtendI32U
                | I::I64ExtendI32S
                | I::I32Eqz
                | I::I32Eq
                | I::I32Ne
                | I::I32LtU
                | I::I32And
                | I::I32Or
                | I::I32Add
                | I::I32Rotl
                | I::I32Rotr
                | I::I32Shl
                | I::I32ShrU
                | I::I32Clz
                | I::I32Ctz
                | I::I32Popcnt
                | I::I64Eqz
                | I::I64Eq
                | I::I64Ne
                | I::I64LtS
                | I::I64LtU
                | I::I64LeS
                | I::I64LeU
                | I::I64GtS
                | I::I64GtU
                | I::I64GeS
                | I::I64GeU
                | I::I64Clz
                | I::I64Ctz
                | I::I64Popcnt
                | I::I64Add
                | I::I64Sub
                | I::I64Mul
                | I::I64DivS
                | I::I64DivU
                | I::I64RemS
                | I::I64RemU
                | I::I64Rotl
                | I::I64Rotr
                | I::I64Shl
                | I::I64ShrS
                | I::I64ShrU
                | I::I64And
                | I::I64Or
                | I::I64Xor
                | I::I64Load(_)
                | I::I64Load8U(_)
                | I::I64Load16U(_)
                | I::I64Load32U(_)
                | I::I64Load32S(_)
                | I::I32Load8U(_)
                | I::I32Load16U(_)
                | I::I64Store(_)
                | I::I64Store8(_)
                | I::I64Store16(_)
                | I::I64Store32(_)
                | I::I32Store8(_)
                | I::MemoryCopy { .. } => {}
                // In particular Return inside a probe must end the probe,
                // never its caller. Keep all such bodies out of line.
                _ => return None,
            }
        }
        if depth != 0 {
            return None;
        }
        let mut candidate = Adapter {
            locals: defined.len() as u32,
            ops: (0..arity as u32)
                .rev()
                .map(I::LocalSet)
                .chain(self.ops.iter().cloned())
                .collect(),
            ..Adapter::default()
        };
        candidate.trim(0);
        let mut ops = Vec::new();
        let mut bytes = Vec::new();
        let mut stream = candidate.ops.into_iter().peekable();
        while let Some(op) = stream.next() {
            let op = match op {
                I::LocalSet(i)
                    if stream
                        .next_if(|o| matches!(o,I::LocalGet(j) if *j==i))
                        .is_some() =>
                {
                    I::LocalTee(i)
                }
                other => other,
            };
            op.encode(&mut bytes);
            ops.push(op);
        }
        Some(Template { ops, bytes })
    }
}

impl Template {
    pub(in crate::soroban::backend) fn framed(&self) -> bool {
        self.ops
            .iter()
            .any(|op| matches!(op, I::LocalGet(_) | I::LocalSet(_) | I::LocalTee(_)))
    }

    fn repeated_cost(&self, uses: usize) -> usize {
        // Charge the entire copy, before credit for removing a call and
        // its body. A relocated u32 local index can gain four bytes.
        // Reserve a new i64 local group and a wider body length per site.
        // Pinned call targets can only get smaller during final numbering.
        let locals = self
            .ops
            .iter()
            .filter(|op| matches!(op, I::LocalGet(_) | I::LocalSet(_) | I::LocalTee(_)))
            .count();
        let declarations = if locals == 0 { 0 } else { 6 };
        uses.saturating_mul(self.bytes.len() + 4 * locals + declarations + 4)
    }

    fn reserve_repeated(&self, uses: usize, remaining: &mut usize) -> bool {
        let cost = self.repeated_cost(uses);
        if cost > PER_ADAPTER || cost > *remaining {
            return false;
        }
        *remaining -= cost;
        true
    }
}

impl Layout {
    pub(in crate::soroban::backend) fn inline_frames(&mut self, adapters: &[Adapter]) -> bool {
        // Preserve targets used by other helpers, including aliases
        // from forwarding and byte-identical bodies. Array input setup
        // and adapter calls with hidden addresses use separate protocols.
        let mut pinned = BTreeSet::new();
        for template in &self.templates {
            for op in &template.ops {
                if let I::Call(target) = op {
                    pinned.insert(*target);
                }
            }
        }
        for (i, helper) in self.helpers.iter().enumerate() {
            if !self.direct.contains(&i)
                || matches!(helper, Helper::ArrayInput)
                || matches!(helper, Helper::Buffer(c) if linear::allocates(c))
            {
                if let Binding::Call(target) = self.bindings[i] {
                    pinned.insert(target);
                }
            }
            for &(_, index) in &adapters[i].checks {
                if let Binding::Call(target) = self.bindings[index as usize] {
                    pinned.insert(target);
                }
            }
        }
        let mut keep = vec![];
        let mut table = vec![];
        let call_bound = self.imports + self.retained.len() as u32;
        let mut numbers = BTreeMap::new();
        let mut remaining = REPEATED_BUDGET;
        let mut candidates = Vec::with_capacity(self.retained.len());
        let mut values = Vec::new();
        for (index, (&id, uses)) in self.retained.iter().zip(self.physical_uses()).enumerate() {
            let target = self.imports + index as u32;
            let adapter = &adapters[id];
            let repeat = self.memory_goal && repeatable(&self.helpers[id], uses);
            let value = self.memory_goal && repeated_value(&self.helpers[id], uses);
            let candidate = if (uses != 1 && !repeat && !value)
                || pinned.contains(&target)
                || !adapter.dynamic.is_empty()
            {
                None
            } else if adapter.checks.is_empty() {
                adapter.frame(self.helpers[id].argc(), call_bound)
            } else {
                // Expand previous aliases and nonframed templates before
                // analyzing local dominance. All remaining internal calls
                // name pinned functions and consume their own arguments.
                Adapter {
                    locals: adapter.locals,
                    ops: adapter.resolved(self, 0),
                    ..Adapter::default()
                }
                .frame(self.helpers[id].argc(), call_bound)
            };
            candidates.push(candidate.filter(|t| {
                if value {
                    // Even a stream of one-byte instructions must stay
                    // small. Count the copies at every physical use.
                    let cost = t.repeated_cost(uses);
                    if cost > PER_ADAPTER || t.ops.len() * uses > 48 {
                        return false;
                    }
                    values.push((cost, index));
                    return true;
                }
                !repeat || t.reserve_repeated(uses, &mut remaining)
            }));
        }
        // Preserve the previous guard/storage choices. Spend only their
        // remaining budget, cheapest first, breaking ties by physical
        // index. Assign all templates and call numbers in original order.
        values.sort_unstable();
        for (cost, index) in values {
            if cost <= remaining {
                remaining -= cost;
            } else {
                candidates[index] = None;
            }
        }
        for (index, (&id, candidate)) in self.retained.iter().zip(candidates).enumerate() {
            let target = self.imports + index as u32;
            if let Some(template) = candidate {
                table.push(Binding::Inline(self.templates.len()));
                self.templates.push(template);
            } else {
                let next = self.imports + keep.len() as u32;
                numbers.insert(target, next);
                table.push(Binding::Call(next));
                keep.push(id);
            }
        }
        if keep.len() != self.retained.len() {
            for template in &mut self.templates {
                for op in &mut template.ops {
                    if let I::Call(target) = op {
                        if *target >= self.imports {
                            // A physical helper target was pinned above,
                            // either by this template or by a relocation.
                            *target = numbers[&*target];
                        }
                    }
                }
                template.bytes = host_checks::encoded(&template.ops);
            }
        }
        self.retarget(keep, &table)
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/frames.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../../tests/internal/repeated_frames.rs"]
mod repeated_tests;

#[cfg(test)]
#[path = "../../../../tests/internal/value_frames.rs"]
mod value_tests;
