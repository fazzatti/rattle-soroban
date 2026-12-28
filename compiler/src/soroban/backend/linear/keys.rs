//! A single-payload enum and its tagged ledger key have the same wire
//! vector. Build that vector at the constructor once when all payload
//! projections flow directly to matching storage adapters. A private
//! descriptor is never substituted for a value in the ledger.
use super::*;

impl Body<'_> {
    pub(in super::super) fn prepared_key(&mut self, c: &Call) -> Res<()> {
        let Op::Storage(name, method) = &c.op else {
            return Err("expected storage operation for a prepared key".into());
        };
        self.storage(name, method, &c.ret, adapters::Access::Prepared);
        Ok(())
    }
}

// Track the word just produced by the projection, below the arguments
// computed after it. Stop at the first consumer. No aliases, control
// transfers or hidden stack effects are accepted along the way.
fn consumer(tail: &[Step]) -> Option<&Call> {
    let mut above = 0usize;
    for step in tail {
        match step {
            Step::Get(_) => above += 1,
            Step::Call(c) if c.args.len() > above => {
                return (c.args.len() == above + 1).then_some(c);
            }
            Step::Call(c) => above = above - c.args.len() + 1,
            _ => return None,
        }
    }
    None
}

fn sites<'a>(code: &'a [Step], calls: &mut Vec<(&'a Call, &'a [Step])>) {
    for (i, step) in code.iter().enumerate() {
        match step {
            Step::Call(c) => calls.push((c, &code[i + 1..])),
            Step::Block(body) => sites(body, calls),
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                sites(a, calls);
                sites(b, calls);
            }
            _ => {}
        }
    }
}

impl Space {
    pub(super) fn reuse_keys(&mut self, defs: &Defs, method: &Method) {
        let mut calls = Vec::new();
        for pack in &self.records {
            let Op::Variant(tag) = &pack.op else { continue };
            // The preceding closed-use analysis guarantees one variant
            // and no other consumers of the enum besides this projection.
            if calls.is_empty() {
                sites(&method.code, &mut calls);
            }
            let project = |c: &Call| {
                matches!(&c.op, Op::Field(_)) && c.args == std::slice::from_ref(&pack.ret)
            };
            let mut selected = BTreeSet::new();
            let mut uses = 0;
            let safe = calls.iter().filter(|(c, _)| project(c)).all(|(_, tail)| {
                let Some(op) = consumer(tail) else {
                    return false;
                };
                let Op::Storage(name, _) = &op.op else {
                    return false;
                };
                let slot = &defs.storage[name];
                uses += 1;
                selected.insert(op);
                matches!(&slot.layout, KeyLayout::Tagged(id) if id == tag)
                    && slot.keys == pack.args
                    && !self.buffered(op)
            });
            // Helpers are selected by typed call, not by instruction.
            // A second site with a raw payload must keep the ordinary
            // storage adapter, so decline the entire substitution.
            if safe
                && uses > calls.iter().filter(|(c, _)| *c == pack).count()
                && uses == calls.iter().filter(|(c, _)| selected.contains(c)).count()
            {
                self.prepared.insert(pack.clone());
                self.prepared.extend(selected.into_iter().cloned());
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/prepared_keys.rs"]
mod tests;
