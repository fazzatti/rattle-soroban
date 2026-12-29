//! A successful extend_contract_data_ttl requires a live entry even when
//! the threshold leaves its expiration unchanged. The very next unwrap of
//! that key can omit its internal missing-value trap. Keep the real read,
//! decoder, all explicit has calls and the TTL operation itself.
use super::*;

struct Proof<'a> {
    layout: &'a Layout,
    bodies: &'a [Adapter],
    get: &'a Call,
    getter: &'a Helper,
    extend: Helper,
}

impl Proof<'_> {
    // Only an immediate tagged constructor or an already prepared key.
    // A prepared key's field projection must lower to the exact identity.
    fn same_key(&self, before: &[Step], locals: &[Ty], space: &linear::Space) -> bool {
        let width = if matches!(self.getter, Helper::Keyed(_)) {
            2
        } else {
            1
        };
        let (prefix, key) = before.split_at(before.len().saturating_sub(width));
        let [leading @ .., threshold, duration, Step::Call(ttl), Step::Drop] = prefix else {
            return false;
        };
        let limit = |s: &Step| {
            matches!(s, Step::Call(Call {
            op: Op::Literal(n), args, ret: Ty::U32
        }) if args.is_empty() && n.parse::<u32>().is_ok())
        };
        if !leading.ends_with(key)
            || !limit(threshold)
            || !limit(duration)
            || space.helper(ttl) != self.extend
        {
            return false;
        }
        match key {
            [Step::Get(i)] => locals.get(*i as usize) == self.get.args.first(),
            [Step::Get(i), Step::Call(field)]
                if matches!(&field.op, Op::Field(k) if k == "1")
                    && field.args.len() == 1
                    && matches!(field.args[0], Ty::Named(_))
                    && locals.get(*i as usize) == field.args.first()
                    && field.ret == self.get.args[0] =>
            {
                let projection = space.helper(field);
                matches!(projection, Helper::Buffer(_))
                    && self
                        .layout
                        .helpers
                        .iter()
                        .position(|h| h == &projection)
                        .is_some_and(|id| {
                            let body = &self.bodies[id];
                            matches!(&body.ops[..], [G(0)])
                                && body.checks.is_empty()
                                && body.dynamic.is_empty()
                        })
            }
            _ => false,
        }
    }

    // Start over inside each branch and on either side of a loop edge.
    // No fact can cross an assignment, a write, auth, a call or a join.
    fn count(&self, code: &[Step], locals: &[Ty], space: &linear::Space) -> Option<usize> {
        let mut n = 0;
        for (i, step) in code.iter().enumerate() {
            match step {
                Step::Call(c) if c == self.get && space.helper(c) == *self.getter => {
                    if !self.same_key(&code[..i], locals, space) {
                        return None;
                    }
                    n += 1;
                }
                Step::Block(body) => n += self.count(body, locals, space)?,
                Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                    n += self.count(a, locals, space)? + self.count(b, locals, space)?;
                }
                _ => {}
            }
        }
        Some(n)
    }
}

// Match both actual key encodings, including the tagged-vector relocation.
// No other helper call or scratch relocation may shift during deletion.
fn tail<'a>(layout: &Layout, body: &'a Adapter, tag: Option<i64>) -> Option<&'a [I<'static>]> {
    if !body.dynamic.is_empty() {
        return None;
    }
    match (&body.ops[..], &body.checks[..], tag) {
        ([G(0), rest @ ..], [], None) => Some(rest),
        ([K(word), G(0), I::Call(id), rest @ ..], [(2, target)], Some(expected))
            if *word == expected
                && id == target
                && matches!(layout.helpers.get(*id as usize), Some(Helper::Vector(2))) =>
        {
            Some(rest)
        }
        _ => None,
    }
}

fn guard(
    p: &Program,
    layout: &Layout,
    hosts: &[&str],
    bodies: &[Adapter],
    spaces: &[linear::Space],
    id: usize,
) -> Option<usize> {
    let getter = &layout.helpers[id];
    let (Helper::Keyed(get) | Helper::Typed(get)) = getter else {
        return None;
    };
    let Op::Storage(name, op) = &get.op else {
        return None;
    };
    let slot = p.defs.storage.get(name)?;
    let (KeyLayout::Tagged(label), [key @ (Ty::U32 | Ty::Address | Ty::Symbol)]) =
        (&slot.layout, &slot.keys[..])
    else {
        return None;
    };
    if op != "get" || !matches!(slot.domain, 0 | 1) || get.args != slot.keys {
        return None;
    }
    let ttl = Call {
        op: Op::Storage(name.clone(), "extend_ttl".into()),
        args: vec![key.clone(), Ty::U32, Ty::U32],
        ret: Ty::Void,
    };
    let (extend, tag) = if matches!(getter, Helper::Keyed(_)) {
        (Helper::Keyed(ttl), None)
    } else {
        let tag = soroban_env_common::Symbol::try_from_small_str(label).ok()?;
        (Helper::Typed(ttl), Some(tag.to_val().get_payload() as i64))
    };
    let ext = layout.helpers.iter().position(|h| h == &extend)?;
    let [K(domain), G(1), G(2), I::Call(bump)] = tail(layout, &bodies[ext], tag)? else {
        return None;
    };
    let rest = tail(layout, &bodies[id], tag)?;
    let [I::LocalSet(1), G(1), K(d1), I::Call(has), I::I64Eqz, I::If(Block::Empty), I::Unreachable, I::End, G(1), K(d2), I::Call(read), ..] =
        rest
    else {
        return None;
    };
    if [*domain, *d1, *d2] != [slot.domain; 3]
        || hosts.get(*bump as usize) != Some(&"extend_contract_data_ttl")
        || hosts.get(*has as usize) != Some(&"has_contract_data")
        || hosts.get(*read as usize) != Some(&"get_contract_data")
        || bodies
            .iter()
            .any(|b| b.checks.iter().any(|&(_, target)| target as usize == id))
    {
        return None;
    }
    // The adapter is shared. A single undominated use, or a mismatch
    // between source and physical call counts, must retain the guard.
    let proof = Proof {
        layout,
        bodies,
        get,
        getter,
        extend,
    };
    let uses = p
        .methods
        .iter()
        .zip(spaces)
        .try_fold(0, |n, (m, s)| Some(n + proof.count(&m.code, &m.locals, s)?))?;
    (uses != 0 && layout.uses.get(id) == Some(&uses))
        .then_some(bodies[id].ops.len() - rest.len() + 1)
}

pub(super) fn install(
    p: &Program,
    layout: &Layout,
    hosts: &[&str],
    bodies: &mut [Adapter],
    spaces: &[linear::Space],
) {
    if p.methods.len() != spaces.len() || layout.helpers.len() != bodies.len() {
        return;
    }
    for id in 0..bodies.len() {
        if let Some(at) = guard(p, layout, hosts, bodies, spaces, id) {
            bodies[id].ops.drain(at..at + 7);
            bodies[id].trim(1);
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/established.rs"]
mod tests;
