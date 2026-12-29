//! A terminal String -> Bytes -> append(private suffix) -> String can
//! copy the prefix into guest memory and make just the final SDK String.
//! The source is an arbitrary sequence of bytes, even if it came from an
//! unchecked ledger entry. Do not infer its length from a constructor.
use super::*;
use I::{LocalSet as Set, LocalTee as Tee};

const PREFIX: &str = "string_to_bytes";
const APPEND: &str = "bytes_append";
const RESULT: &str = "bytes_to_string";
const BULK: &str = "bytes_new_from_linear_memory";
const LENGTH: &str = "string_len";
const COPY: &str = "string_copy_to_linear_memory";
const STRING: &str = "string_new_from_linear_memory";

// plan_prepend has already established the single, private suffix and
// its immediate consumer. Neither apparent Bytes local may be observed
// after the append. Both conversion helpers will become identities.
fn terminal(method: &Method, sig: &Signature) -> bool {
    let Some(i) = method
        .code
        .iter()
        .position(|s| matches!(s, Step::Bounded(..)))
    else {
        return false;
    };
    let [Step::Bounded(..), Step::Drop, Step::Get(src), Step::Call(convert), Step::Set(tmp), Step::Get(input), Step::Get(suffix), Step::Call(append), Step::Set(dst), tail @ ..] =
        &method.code[i..]
    else {
        return false;
    };
    let tail = match tail {
        [Step::Call(unit), Step::Drop, rest @ ..]
            if matches!(&unit.op, Op::Literal(n) if n == "0")
                && unit.ret == Ty::Void
                && unit.args.is_empty() =>
        {
            rest
        }
        _ => tail,
    };
    matches!(tail, [Step::Get(output), Step::Call(result)]
        if sig.ret == Ty::String
            && tmp == input && tmp == dst && tmp == output && tmp != suffix
            && method.locals.get(*src as usize) == Some(&Ty::String)
            && method.locals.get(*tmp as usize) == Some(&Ty::Bytes)
            && host(convert, PREFIX, &[Ty::String], Ty::Bytes)
            && host(append, APPEND, &[Ty::Bytes, Ty::Bytes], Ty::Bytes)
            && host(result, RESULT, &[Ty::Bytes], Ty::String))
}

impl Body<'_> {
    fn join_string(&mut self) {
        let base = self.temp();
        let tagged = self.temp();
        let length = self.temp();
        let suffix = self.temp();
        let total = self.temp();
        let after = self.temp();
        let position = self.temp();
        // Resolve this one base after all static reservations. Keep the
        // prefix length, suffix length and end wide until reserve_scratch
        // has checked the full Wasm32 range and grown the missing pages.
        self.ops(&[K(0), Set(base), G(0)]);
        self.host(LENGTH);
        self.ops(&[
            Tee(tagged),
            K(32),
            I::I64ShrU,
            Tee(length),
            G(1),
            K(32),
            I::I64ShrU,
            Tee(suffix),
            I::I64Add,
            Tee(total),
            G(base),
            I::I64Add,
            Set(after),
        ]);
        self.reserve_scratch(after);
        self.ops(&[
            G(0),
            K(4),
            G(base),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
            Tee(position),
            G(tagged),
        ]);
        self.host(COPY);
        // The suffix is still in the original fixed transfer area. The
        // destination starts after every static byte, so neither copy can
        // clobber live tables, cached handles or a caller's private data.
        self.ops(&[
            I::Drop,
            G(base),
            G(length),
            I::I64Add,
            I::I32WrapI64,
            G(1),
            I::I32WrapI64,
            G(suffix),
            I::I32WrapI64,
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
            G(position),
            G(total),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
        ]);
        self.host(STRING);
    }
}

impl Adapter {
    pub(in crate::soroban::backend) fn resolve_string_append(&mut self, total: usize) {
        debug_assert!(matches!(self.ops.first(), Some(K(0))));
        self.ops[0] = K(total.next_multiple_of(8) as i64);
    }
}

impl Pool {
    // Helpers are interned by typed call across the entire module. Change
    // the adapters only if *all* uses are the same terminal sequence and
    // none of the old imports is needed by an unrelated host operation.
    pub(in crate::soroban::backend) fn merge_string_append(
        &mut self,
        program: &Program,
        layout: &mut Layout,
        bodies: &mut [Adapter],
        spaces: &[Space],
        total: usize,
    ) -> Option<usize> {
        if total > 32768 || spaces.iter().any(|s| s.observes_handles) {
            return None;
        }
        let count = program
            .methods
            .iter()
            .zip(spaces)
            .filter(|(m, s)| s.prepend && terminal(m, &program.defs.functions[&m.name]))
            .count();
        if count == 0 {
            return None;
        }
        let helper = |name: &str| {
            layout.helpers.iter().position(|h| match h {
                Helper::Prepend(c) if name == APPEND => {
                    host(c, name, &[Ty::Bytes, Ty::Bytes], Ty::Bytes)
                }
                Helper::Typed(c) if name == PREFIX => host(c, name, &[Ty::String], Ty::Bytes),
                Helper::Typed(c) if name == RESULT => host(c, name, &[Ty::Bytes], Ty::String),
                _ => false,
            })
        };
        let ids = [helper(PREFIX)?, helper(APPEND)?, helper(RESULT)?];
        if ids.iter().any(|&id| {
            layout.uses[id] != count
                || !bodies[id].checks.is_empty()
                || !bodies[id].dynamic.is_empty()
        }) {
            return None;
        }
        let mut removed = BTreeSet::from([PREFIX, APPEND, RESULT, BULK]);
        for (id, body) in bodies.iter().enumerate() {
            if ids.contains(&id) {
                continue;
            }
            for (pc, op) in body.ops.iter().enumerate() {
                if let I::Call(host) = op {
                    if body.checks.binary_search_by_key(&pc, |&(i, _)| i).is_err() {
                        removed.remove(self.hosts[*host as usize]);
                    }
                }
            }
        }
        let added = [LENGTH, COPY, STRING]
            .iter()
            .filter(|name| !self.hosts.contains(name))
            .count();
        if ![PREFIX, APPEND, RESULT]
            .iter()
            .all(|name| removed.contains(name))
            || added >= removed.len()
        {
            return None;
        }
        let [prefix, append, result] = ids;
        for i in [prefix, result] {
            bodies[i].ops = vec![G(0)];
        }
        let mut b = Body::new(self, layout, &program.defs, 2);
        b.join_string();
        bodies[append] = b.finish(2);
        // No instruction still calls a removed import. Use the existing
        // remapper before the key cache saves its bulk constructor.
        let new = self.hosts.iter().position(|&name| name == STRING).unwrap();
        let redirects = self
            .hosts
            .iter()
            .map(|name| removed.contains(name).then_some(new))
            .collect::<Vec<_>>();
        self.redirect(bodies, &redirects, false);
        Some(append)
    }
}

#[cfg(test)]
#[path = "../../../../../tests/internal/prepend_strings.rs"]
mod tests;
