//! A key like Limit((owner, delegate)) contains a real two-element SDK
//! vector. Reuse it only when the omitted projection's tuple decoder can
//! neither fail nor rebuild a member. No raw vector becomes a guest pointer.
use super::*;

impl Uses<'_> {
    pub(super) fn key_pair(
        &self,
        defs: &Defs,
        method: &Method,
        space: &Space,
        payload: &Ty,
        owner: &Ty,
    ) -> bool {
        let Ty::Tuple(fields) = payload else {
            return false;
        };
        if fields.len() != 2
            || !fields.iter().all(word)
            || space.enabled
            || space.observes_handles
            || !space.offsets.is_empty()
            || self.repeats
            || !self.closed(defs, method, payload, false, None)
        {
            return false;
        }
        // keys() separately requires a single closed variant. Its own
        // projections just recover the same immutable tuple. Reject any
        // other source, including a lookup, cast, option or private return.
        let mut producers = self.calls.iter().copied().filter(|c| {
            contains(&c.ret, payload)
                && !matches!(&c.op, Op::Field(k) if k == "1"
                    && c.args == std::slice::from_ref(owner) && &c.ret == payload)
        });
        let Some(pair) = producers.next() else {
            return false;
        };
        if producers.next().is_some()
            || !matches!(&pair.op, Op::Pack(keys) if keys.is_empty())
            || &pair.args != fields
            || &pair.ret != payload
            || !matches!(space.helper(pair), Helper::Typed(_))
        {
            return false;
        }
        // Require both words directly from immutable typed parameters.
        // The public ABI guards remain in place. Private calls already
        // supply typed SDK values. No branch or reassignment may hide a
        // different input between those checks and the one constructor.
        let sig = &defs.functions[&method.name];
        let mut code = method.code.as_slice();
        if sig.public {
            for (i, (_, t)) in sig.args.iter().enumerate() {
                let [Step::Get(a), Step::Call(c), Step::Set(b), rest @ ..] = code else {
                    return false;
                };
                if a != b
                    || *a as usize != i
                    || c.op != Op::Check
                    || c.args != std::slice::from_ref(t)
                    || &c.ret != t
                {
                    return false;
                }
                code = rest;
            }
        }
        for (i, step) in code.iter().enumerate() {
            match step {
                Step::Call(c) if c == pair => {
                    return matches!(&code[..i], [.., Step::Get(a), Step::Get(b)]
                        if sig.args.get(*a as usize).is_some_and(|(_, t)| t == &fields[0])
                            && sig.args.get(*b as usize).is_some_and(|(_, t)| t == &fields[1]));
                }
                Step::Call(_) | Step::Get(_) | Step::Drop => {}
                _ => return false,
            }
        }
        false
    }
}

#[cfg(test)]
#[path = "../../../../../tests/internal/key_pairs.rs"]
mod tests;
