//! The empty SDK vector literal in a storage fallback has no operands,
//! effects or fallible conversions. If its handle cannot be observed,
//! materialize it only on a miss. Keep both logical sites for replay.
use super::*;

fn literal(c: &Call) -> bool {
    matches!(&c.op, Op::Pack(keys) if keys.is_empty())
        && c.args.is_empty()
        && matches!(c.ret, Ty::Vec(_))
}

fn fallback(c: &Call) -> bool {
    c.op == Op::Or
        && matches!(&c.args[..], [Ty::Option(inner), t @ Ty::Vec(_)]
            if inner.as_ref() == t && t == &c.ret)
}

#[derive(Default)]
struct Uses<'a> {
    pairs: BTreeSet<&'a Call>,
    other: BTreeSet<&'a Ty>,
}

impl<'a> Uses<'a> {
    fn scan(&mut self, mut code: &'a [Step], space: &Space) {
        while let Some((step, rest)) = code.split_first() {
            if let [Step::Call(read), Step::Call(empty), Step::Call(select), tail @ ..] = code {
                if matches!(&read.op, Op::Storage(_, method) if method == "lookup")
                    && literal(empty)
                    && fallback(select)
                    && select.ret == empty.ret
                    && read.ret == select.args[0]
                    && [read, empty, select]
                        .iter()
                        .all(|c| matches!(space.helper(c), Helper::Typed(_)))
                {
                    self.pairs.extend([empty, select]);
                    code = tail;
                    continue;
                }
            }
            // Selection is by call signature throughout a method. An
            // unpaired occurrence in either arm must keep its SDK word.
            match step {
                Step::Call(c) if literal(c) || fallback(c) => {
                    self.other.insert(&c.ret);
                }
                Step::Block(b) | Step::Old(b) => self.scan(b, space),
                Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                    self.scan(a, space);
                    self.scan(b, space);
                }
                _ => {}
            }
            code = rest;
        }
    }
}

pub(super) fn plan(p: &Program, spaces: &mut [Space]) {
    if !p.defs.no_user_conversions() {
        return;
    }
    for (m, s) in p.methods.iter().zip(spaces) {
        // The component includes callers and callees that could inspect
        // later handles, even when the fallback itself never escapes.
        if s.observes_handles || s.enabled {
            continue;
        }
        let mut uses = Uses::default();
        uses.scan(&m.code, s);
        s.packed.extend(
            uses.pairs
                .into_iter()
                .filter(|c| !uses.other.contains(&c.ret))
                .cloned(),
        );
    }
}

pub(super) fn emit(body: &mut Body<'_>, c: &Call) -> bool {
    if literal(c) {
        // The only consumer is the next adapter. Pass the Void sentinel
        // rather than constructing a vector that may immediately be lost.
        body.ops(&[K(2)]);
    } else if fallback(c) {
        // The original lookup already checked the stored value. Its
        // errors still occur before any part of the fallback executes.
        body.ops(&[G(0), G(1), I::I64Eq, I::If(Block::Result(I64))]);
        body.host("vec_new");
        body.ops(&[I::Else, G(0), I::End]);
    } else {
        return false;
    }
    true
}

#[cfg(test)]
#[path = "../../../../../tests/internal/empty_defaults.rs"]
mod tests;
