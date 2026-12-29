//! One-way materialization of a private word array. Only a final
//! Vec::from_array(&e, local) qualifies, optionally followed by scalar
//! local reads and a tuple constructor. A vector object never enters
//! this path as an input or as an intermediate local.
use super::*;

fn scalar(t: &Ty) -> bool {
    matches!(t, Ty::Bool | Ty::U32 | Ty::I32)
}

pub(super) struct Exit<'a> {
    pub prefix: &'a [Step],
    pub array: &'a Ty,
    pub result: &'a Call,
}

// The same typed array-to-Vec conversion can occur as the backing view
// for a private edit. Require those earlier uses to feed another operation
// within the same block. Do not reinterpret a discarded SDK object.
fn internal_views(code: &[Step], output: &Call) -> bool {
    code.iter().enumerate().all(|(i, step)| match step {
        Step::Call(c) if c == output => {
            matches!(code.get(i + 1), Some(Step::Get(_) | Step::Call(_)))
        }
        Step::Block(body) => internal_views(body, output),
        Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
            internal_views(a, output) && internal_views(b, output)
        }
        _ => true,
    })
}

pub(super) fn vector<'a>(m: &'a Method, sig: &Signature) -> Option<Exit<'a>> {
    if !sig.public || sig.args.iter().any(|(_, t)| !scalar(t)) {
        return None;
    }
    let (Step::Call(result), before) = m.code.split_last()? else {
        return None;
    };
    if result.ret != sig.ret {
        return None;
    }
    let (view, prefix) = match &result.ret {
        Ty::Vec(_) if internal_views(before, result) => (result, before),
        Ty::Tuple(fields) if tuple(result) && fields == &result.args => {
            let tail = &fields[1..];
            let (rest, reads) = before.split_at(before.len().checked_sub(tail.len())?);
            for (step, ty) in reads.iter().zip(tail) {
                let Step::Get(slot) = step else { return None };
                if !scalar(ty) || m.locals.get(*slot as usize) != Some(ty) {
                    return None;
                }
            }
            let (Step::Call(view), prefix) = rest.split_last()? else {
                return None;
            };
            if view.ret != fields[0] {
                return None;
            }
            (view, prefix)
        }
        _ => return None,
    };
    let (prefix, array, _) = source(m, view, prefix)?;
    Some(Exit {
        prefix,
        array,
        result,
    })
}

fn source<'a>(
    m: &'a Method,
    view: &'a Call,
    prefix: &'a [Step],
) -> Option<(&'a [Step], &'a Ty, u32)> {
    // In SDK mode from_array also requests a fresh host object. It
    // will be materialized by output_vector, never by an intermediate
    // slice of a private descriptor. Keep the same typed-array proof.
    let prefix = match prefix {
        [rest @ .., Step::Call(c)]
            if c.op == Op::FreshVector
                && c.args == view.args
                && c.args.as_slice() == std::slice::from_ref(&c.ret) =>
        {
            rest
        }
        _ => prefix,
    };
    let (
        Op::Representation,
        [array @ Ty::Array(t, 1..=8192)],
        Ty::Vec(elem),
        Some(Step::Get(slot)),
    ) = (&view.op, view.args.as_slice(), &view.ret, prefix.last())
    else {
        return None;
    };
    if !scalar(elem) || t != elem || m.locals.get(*slot as usize) != Some(array) {
        return None;
    }
    Some((prefix, array, *slot))
}

// A pair of fixed local arrays needs two bulk copies, then a tuple of
// the two returned SDK handles. No public object can occupy either slot.
pub(super) fn pair<'a>(m: &'a Method, sig: &Signature) -> Option<&'a Call> {
    let (Step::Call(result), before) = m.code.split_last()? else {
        return None;
    };
    let Ty::Tuple(types) = &sig.ret else {
        return None;
    };
    if !sig.public
        || !sig.args.iter().all(|(_, t)| scalar(t))
        || !tuple(result)
        || result.ret != sig.ret
        || result.args != *types
        || !matches!(types.as_slice(), [Ty::Vec(_), Ty::Vec(_)])
    {
        return None;
    }
    let (Step::Call(right), before) = before.split_last()? else {
        return None;
    };
    let (prefix, _, b) = source(m, right, before)?;
    let (Step::Call(left), before) = prefix[..prefix.len() - 1].split_last()? else {
        return None;
    };
    let (_, _, a) = source(m, left, before)?;
    (a != b && left.ret == types[0] && right.ret == types[1]).then_some(result)
}

// A normal tuple of descriptors is a private snapshot. This special
// tuple cannot be an intermediate buffer (words(Vec) is unknown). It
// packs the newly created host object with the remaining scalar values.
pub(super) fn tuple(c: &Call) -> bool {
    matches!((&c.op,&c.ret,c.args.as_slice()),
        (Op::Pack(fields),Ty::Tuple(_),[Ty::Vec(_),_,..]) if fields.is_empty())
}

impl Body<'_> {
    fn materialize_vector(&mut self, id: u32) {
        // The payload is already an aligned array of validated Val
        // words. Give the host the actual address and length as separate
        // tagged U32Val arguments. The packed descriptor stays private.
        self.ops(&[
            G(id),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
            G(id),
            K(!0xffff_ffff),
            I::I64And,
            K(4),
            I::I64Or,
        ]);
        self.host("vec_new_from_linear_memory");
    }

    pub(super) fn output_vector(&mut self, c: &Call) {
        self.materialize_vector(0);
        if c.args.len() > 1 {
            for (i, t) in c.args.iter().enumerate().skip(1) {
                if matches!(t, Ty::Vec(_)) {
                    self.materialize_vector(i as u32);
                } else {
                    self.ops(&[G(i as u32)]);
                }
            }
            self.invoke(Helper::Vector(c.args.len()));
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/vector_outputs.rs"]
mod tests;
