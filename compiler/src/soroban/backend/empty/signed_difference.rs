//! I256 subtraction and addition share the SDK overflow domain. If the
//! negated subtrahend is always an immediate, the existing addition entry
//! can also perform the subtraction. Leave general I256 and raw calls alone.
use super::*;
use I::{I64Const as K, LocalGet as G};

fn small(last: Option<&Step>, known: &BTreeSet<u32>) -> bool {
    match last {
        Some(Step::Get(slot)) => known.contains(slot),
        Some(Step::Call(Call {
            op: Op::Literal(n),
            args,
            ret: Ty::I256,
        })) => args.is_empty() && n.parse::<i64>().is_ok_and(|v| v.unsigned_abs() < (1 << 55)),
        Some(Step::Call(Call {
            op: Op::IntCast | Op::Convert,
            args,
            ret: Ty::I256,
        })) => matches!(args.as_slice(), [t] if t.integer().is_some_and(|(w,_)| w <= 32)),
        _ => false,
    }
}

fn analyze(code: &[Step], sub: &Call, known: &mut BTreeSet<u32>, branches: bool) -> bool {
    // A slot assigned anywhere inside control flow can have a different
    // value on loop re-entry. Invalidate it before scanning either arm.
    // Only an unconditional top-level setter can reestablish the fact.
    for (i, step) in code.iter().enumerate() {
        let before = code[..i].last();
        let (first, second) = match step {
            Step::Set(slot) => {
                if !branches && small(before, known) {
                    known.insert(*slot);
                } else {
                    known.remove(slot);
                }
                continue;
            }
            Step::Call(c) if c == sub && !small(before, known) => return false,
            Step::Block(body) => (body, None),
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => (a, Some(b)),
            _ => continue,
        };
        if !branches {
            forget(step, known);
        }
        if !analyze(first, sub, known, true)
            || second.is_some_and(|body| !analyze(body, sub, known, true))
        {
            return false;
        }
    }
    true
}

fn forget(step: &Step, known: &mut BTreeSet<u32>) {
    match step {
        Step::Set(i) => {
            known.remove(i);
        }
        Step::Block(b) => b.iter().for_each(|s| forget(s, known)),
        Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
            a.iter().chain(b).for_each(|s| forget(s, known))
        }
        _ => {}
    }
}

impl Pool {
    pub(in super::super) fn merge_signed_difference(
        &mut self,
        program: &Program,
        layout: &Layout,
        bodies: &mut [Adapter],
    ) {
        let find = |name| self.hosts.iter().position(|&s| s == name);
        let (Some(src), Some(dst)) = (find("i256_sub"), find("i256_add")) else {
            return;
        };
        let sub = Call {
            op: Op::Arithmetic("-".into()),
            args: vec![Ty::I256; 2],
            ret: Ty::I256,
        };
        let Some(id) = layout
            .helpers
            .iter()
            .position(|h| matches!(h,Helper::Typed(c) if c==&sub))
        else {
            return;
        };
        // Require exactly one physical use, in the canonical arithmetic
        // tail. Relocated calls from other helpers have no proof about
        // their second operand. Explicit host calls pin the original import.
        let body = &bodies[id];
        let [before @ .., G(0), G(1), I::Call(i)] = body.ops.as_slice() else {
            return;
        };
        let pos = before.len() + 1;
        if *i as usize != src
            || !body.checks.is_empty()
            || !body.dynamic.is_empty()
            || bodies.iter().enumerate().any(|(index, b)| {
                b.checks.iter().any(|&(_, target)| target as usize == id)
                    || b.ops.iter().enumerate().any(|(pc, op)| {
                        matches!(op,I::Call(k) if *k as usize==src)
                            && (index != id || pc != pos + 1)
                            && b.checks.binary_search_by_key(&pc, |&(at, _)| at).is_err()
                    })
            })
            || !program
                .methods
                .iter()
                .all(|m| analyze(&m.code, &sub, &mut BTreeSet::new(), false))
        {
            return;
        }
        // 2*tag - (256*q + tag) = 256*(-q) + tag. The exceptional
        // -2^55 is excluded above. A large or overflowing answer still
        // takes exactly one signed SDK operation with the same outcome.
        let tag = Ty::I256.tag().unwrap();
        bodies[id]
            .ops
            .splice(pos..=pos, [K(2 * tag), G(1), I::I64Sub]);
        let mut redirects = vec![None; self.hosts.len()];
        redirects[src] = Some(dst);
        self.redirect(bodies, &redirects, false);
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/signed_difference.rs"]
mod tests;
