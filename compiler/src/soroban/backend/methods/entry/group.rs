//! Fuse a short trailing run of identical i32/u32 entry validations.
//! No read may move across another operation. Each input stays in its
//! own ABI slot and a non-canonical low word still traps before the body.
use super::*;
use wasmparser::{Operator as W, OperatorsReader};

#[derive(Clone, Copy)]
pub(in crate::soroban::backend) struct Group {
    first: u32,
    end: u32,
    helper: usize,
}

impl Group {
    fn candidate(layout: &Layout, adapters: &[Adapter], method: &Method, n: usize) -> Option<Self> {
        let prefix = method.code.get(..3 * n)?;
        let [.., Step::Call(call), Step::Set(_)] = prefix else {
            return None;
        };
        let helper = layout
            .helpers
            .iter()
            .position(|h| matches!(h,Helper::Typed(c) if c==call))?;
        let (_, tag) = typed(layout, helper)?;
        if !pure(&adapters[helper], tag) {
            return None;
        }
        // These are adjacent method arguments. A parameter write, a
        // different adapter or even a reordering of the words ends a run.
        let count=prefix.chunks_exact(3).enumerate().rev().take_while(|(i,triple)|
            matches!(*triple,[Step::Get(a),Step::Call(c),Step::Set(b)] if a==b && *a as usize==*i && c==call)
        ).count();
        (count >= 3).then_some(Self {
            first: (n - count) as u32,
            end: n as u32,
            helper,
        })
    }

    pub(in crate::soroban::backend) fn plan(
        program: &Program,
        layout: &mut Layout,
        adapters: &[Adapter],
    ) -> Vec<Option<Self>> {
        let mut totals = BTreeMap::<usize, (usize, usize)>::new();
        let mut groups = vec![];
        for method in &program.methods {
            let sig = &program.defs.functions[&method.name];
            let n = sig.args.len();
            let group = if sig.public && n >= 3 {
                Self::candidate(layout, adapters, method, n)
            } else {
                None
            };
            if let Some(group) = group {
                let (calls, cost) = totals.entry(group.helper).or_default();
                let count = group.width();
                *calls += count;
                // 4n+3 instructions replace n get/call/set triples.
                // Charge a lost tee if the last parameter is read next.
                let tee = matches!(method.code.get(n*3),Some(Step::Get(i)) if *i==group.end-1);
                *cost += count + 3 + usize::from(tee);
            }
            groups.push(group)
        }
        for (id, (calls, cost)) in totals {
            // Require the entire unary validator to go away. It contains
            // nine instructions, plus a function worth just over seven
            // instructions in the protocol 30 parsed-module rent model.
            // The replacement costs four bytes per run, plus two for a
            // lost tee. At most two runs fit this instruction allowance.
            let (_, tag) = typed(layout, id).unwrap();
            if calls == layout.uses[id]
                && cost <= 16
                && !adapters
                    .iter()
                    .enumerate()
                    .any(|(other, a)| other != id && pure(a, tag))
            {
                layout.accepted.insert(id, calls);
            }
        }
        for group in &mut groups {
            if group.is_some_and(|g| !layout.accepted.contains_key(&g.helper)) {
                *group = None;
            }
        }
        groups
    }

    fn width(self) -> usize {
        (self.end - self.first) as usize
    }

    pub(in crate::soroban::backend) fn bounds(self) -> std::ops::Range<usize> {
        self.first as usize * 3..self.end as usize * 3
    }

    pub(in crate::soroban::backend) fn emit(
        self,
        layout: &Layout,
        body: &mut locals::Emitter,
        labels: &mut Labels,
    ) {
        let (_, tag) = typed(layout, self.helper).unwrap();
        labels.sites.push(Site {
            at: body.position(),
            action: Action::Group(self),
        });
        for i in self.first..self.end {
            labels.reads.take(i);
            body.instruction(&I::LocalGet(i))
                .instruction(&I::I64Const(i64::from(tag)))
                .instruction(&I::I64Xor);
            if i != self.first {
                body.instruction(&I::I64Or);
            }
        }
        // Each mismatching tag or reserved bit survives the OR. Only
        // the high halves contain payload bits that may be ignored.
        body.instruction(&I::I32WrapI64)
            .instruction(&I::If(Block::Empty))
            .instruction(&I::Unreachable)
            .instruction(&I::End);
    }

    pub(in crate::soroban::backend) fn lift(
        self,
        input: &mut OperatorsReader<'_>,
        layout: &Layout,
        code: &mut Code,
    ) -> Res<()> {
        let (call, tag) = typed(layout, self.helper).ok_or("expected a grouped word check")?;
        for i in self.first..self.end {
            if !matches!(input.read(),Ok(W::LocalGet{local_index}) if local_index==i)
                || !matches!(input.read(),Ok(W::I64Const{value}) if value==i64::from(tag))
                || !matches!(input.read(), Ok(W::I64Xor))
                || (i != self.first && !matches!(input.read(), Ok(W::I64Or)))
            {
                return Err("incorrect grouped entry operand".into());
            }
            code.extend([Step::Get(i), Step::Call(call.clone()), Step::Set(i)]);
        }
        if !matches!(input.read(), Ok(W::I32WrapI64))
            || !matches!(
                input.read(),
                Ok(W::If {
                    blockty: wasmparser::BlockType::Empty
                })
            )
            || !matches!(input.read(), Ok(W::Unreachable))
            || !matches!(input.read(), Ok(W::End))
        {
            return Err("incorrect grouped entry trap".into());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../../tests/internal/grouped_entry.rs"]
mod tests;
