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
        Ty::Vec(_) => (result, before),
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
    Some(Exit {
        prefix,
        array,
        result,
    })
}

// A normal tuple of descriptors is a private snapshot. This special
// tuple cannot be an intermediate buffer (words(Vec) is unknown). It
// packs the newly created host object with the remaining scalar values.
pub(super) fn tuple(c: &Call) -> bool {
    matches!((&c.op,&c.ret,c.args.as_slice()),
        (Op::Pack(fields),Ty::Tuple(_),[Ty::Vec(_),_,..]) if fields.is_empty())
}

impl Body<'_> {
    pub(super) fn output_vector(&mut self, argc: u32) {
        // The payload is already an aligned array of validated Val
        // words. Give the host the actual address and length as separate
        // tagged U32Val arguments. The packed descriptor stays private.
        self.ops(&[
            G(0),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
            G(0),
            K(!0xffff_ffff),
            I::I64And,
            K(4),
            I::I64Or,
        ]);
        self.host("vec_new_from_linear_memory");
        if argc > 1 {
            for i in 1..argc {
                self.ops(&[G(i)]);
            }
            self.invoke(Helper::Vector(argc as usize));
        }
    }
}
