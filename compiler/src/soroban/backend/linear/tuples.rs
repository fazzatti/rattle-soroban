//! The frontend already splits straight-line products into locals.
//! At a conditional join keep the single result word, but use the
//! private arena when the only consumer is an immediate destructure.
//! Helper choice applies to the entire method, so two matching field
//! reads alone do not suffice. Exclude all other uses of the pair.

use super::*;

fn scalar(t: &Ty) -> bool {
    matches!(t, Ty::Bool | Ty::U32 | Ty::I32)
}

// Restrict the surrounding computation to scalar lanes and their
// private array/search adapters. No nested tuple or SDK object can
// supply a second producer, receive a descriptor, or observe a handle.
fn plain(t: &Ty) -> bool {
    match t {
        Ty::Void | Ty::Ordering => true,
        Ty::Array(element, _) | Ty::Slice(element, _) | Ty::Vec(element) => scalar(element),
        Ty::LocalResult(ok, err) => **ok == Ty::U32 && **err == Ty::U32,
        _ => scalar(t),
    }
}

fn separate(code: &[Step], locals: &[Ty]) -> bool {
    code.iter().all(|step| match step {
        Step::Get(i) | Step::Set(i) => locals.get(*i as usize).is_some_and(plain),
        Step::Call(c) => plain(&c.ret) && c.args.iter().all(plain),
        Step::If(a, b) | Step::Bounded(a, b, _) => separate(a, locals) && separate(b, locals),
        Step::Drop => true,
        // Includes calls to other methods, nonlocal exits and unbounded loops.
        _ => false,
    })
}

// Every continuing arm finishes by constructing the same pair here.
// A lowered exhaustive match has a final assert(false) of the result
// type. Preserve the trap and never interpret a successful Assert as
// a private pointer.
fn arm(code: &[Step], locals: &[Ty], pair: &Ty, fields: &[Ty]) -> bool {
    match code {
        [prefix @ .., Step::Call(c)] if matches!(&c.op, Op::Pack(names) if names.is_empty()) => {
            &c.ret == pair && c.args == fields && separate(prefix, locals)
        }
        [prefix @ .., Step::If(a, b)] => {
            separate(prefix, locals) && arm(a, locals, pair, fields) && arm(b, locals, pair, fields)
        }
        [Step::Call(zero), Step::Call(check)] => {
            matches!(&zero.op, Op::Literal(v) if v == "0")
                && zero.args.is_empty()
                && zero.ret == Ty::Bool
                && check.op == Op::Assert
                && check.args == [Ty::Bool]
                && &check.ret == pair
        }
        _ => false,
    }
}

pub(super) fn candidate(sig: &Signature, m: &Method) -> Option<Ty> {
    if !sig.public || sig.args.iter().any(|(_, t)| !scalar(t)) {
        return None;
    }
    let at = m.code.windows(2).position(|w| {
        matches!(w,
            [Step::If(..), Step::Set(i)] if matches!(m.locals.get(*i as usize), Some(Ty::Tuple(_)))
        )
    })?;
    let (before, rest) = m.code.split_at(at);
    let [Step::If(yes, no), Step::Set(slot), Step::Get(left), Step::Call(first), Step::Set(x), Step::Get(right), Step::Call(second), Step::Set(y), tail @ ..] =
        rest
    else {
        return None;
    };
    let pair = &m.locals[*slot as usize];
    let fields = match pair {
        Ty::Tuple(fields) if fields.len() == 2 && fields.iter().all(scalar) => fields,
        _ => return None,
    };
    // A separate final pack can still create the public SDK tuple.
    // Keep that pack typed even if its first two fields are our pair.
    let after = match (&sig.ret, tail) {
        (Ty::Tuple(out), [prefix @ .., Step::Call(c)])
            if &sig.ret != pair
                && out.iter().all(scalar)
                && c.ret == sig.ret
                && c.args == *out
                && matches!(&c.op,Op::Pack(names) if names.is_empty()) =>
        {
            prefix
        }
        (t, _) if scalar(t) => tail,
        _ => return None,
    };
    let field = |c: &Call, key: &str, ty: &Ty, dest: u32| {
        matches!(&c.op, Op::Field(k) if k == key)
            && c.args.as_slice() == std::slice::from_ref(pair)
            && &c.ret == ty
            && dest as usize >= sig.args.len()
            && m.locals.get(dest as usize) == Some(ty)
    };
    (left == slot
        && right == slot
        && x != y
        && field(first, "0", &fields[0], *x)
        && field(second, "1", &fields[1], *y)
        && separate(before, &m.locals)
        && separate(after, &m.locals)
        && arm(yes, &m.locals, pair, fields)
        && arm(no, &m.locals, pair, fields))
    .then(|| pair.clone())
}
