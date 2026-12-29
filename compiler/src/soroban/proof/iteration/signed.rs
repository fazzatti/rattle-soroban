//! An SDK account can authenticate a vector in a private helper and
//! then apply a separate policy to the invocation contexts. Re-enter
//! those *inlined* blocks with their original exits and ? propagation.
//! SDK signature verification is an opaque host validation request.
use super::vector::*;
use super::*;

mod policy;

#[cfg(test)]
#[path = "../../../../tests/internal/signed.rs"]
mod tests;

const INVALID: &str = "expected a nonempty signature vector with one ordered validation per element, propagation of failures and Ok(())";

fn success(ret: &Ty) -> Code {
    Expr::call(Op::Wrap, vec![Expr::void()], ret.clone()).code
}

// A local exit must deliver a correctly tagged Result to the outer
// propagation site. Only a policy helper may finish an item early with
// Ok. In the signature loop that would skip a validation.
fn typed_exit(code: &[Step], result: &Ty, allow_success: bool) -> bool {
    match (code.last(), result) {
        (Some(Step::Call(call)), Ty::Result(ok, err)) if &call.ret == result => {
            let arg = if allow_success && call.op == Op::Wrap {
                ok
            } else if call.op == Op::Failure {
                err
            } else {
                return false;
            };
            call.args.as_slice() == std::slice::from_ref(arg.as_ref())
        }
        _ => false,
    }
}

// Check the caller's ?, including its forwarding of the *same* error.
// Otherwise replacing a helper's residual with a fresh Ok could make
// failed validation look like a successful outer invocation.
fn propagation(saved: u32, ret: &Ty, error: &Ty) -> Code {
    let value = slot(saved, ret.clone());
    let mut code = vec![Step::Set(saved)];
    code.extend(Expr::call(Op::IsSome, vec![value.clone()], Ty::Bool).code);
    let err = Expr::call(Op::UnwrapError, vec![value.clone()], error.clone());
    let mut stop = Expr::call(Op::Failure, vec![err], ret.clone()).code;
    stop.push(Step::Return);
    code.push(Step::If(Expr::void().code, stop));
    code.push(Step::Drop);
    code.extend(Expr::call(Op::Unwrap, vec![value], Ty::Void).code);
    code.push(Step::Drop);
    code
}

// A traversal has no hidden dependencies from earlier positions.
// A successful check may read the snapshot and digest, inspect storage
// and compute arguments. Only a typed failure can leave its enclosing
// blocks before the final validation. No other host effects are allowed.
fn validation(body: &[Step], defined: &mut BTreeSet<u32>, saved: u32, ret: &Ty) -> bool {
    body.iter().enumerate().all(|(i, step)| match step {
        Step::Get(k) => defined.contains(k),
        Step::Set(k) if (7..saved).contains(k) => {
            defined.insert(*k);
            true
        }
        Step::Call(c) => match &c.op {
            Op::Host(id) | Op::ExplicitHost(id) => id == "vec_get",
            Op::Storage(_, id) => id == "has",
            Op::Arithmetic(_)
            | Op::Field(_)
            | Op::Literal(_)
            | Op::Data(_)
            | Op::Convert
            | Op::Failure => true,
            _ => false,
        },
        Step::Leave(2) => i + 1 == body.len() && typed_exit(&body[..i], ret, false),
        Step::If(yes, no) => {
            let mut other = defined.clone();
            let valid =
                validation(yes, defined, saved, ret) && validation(no, &mut other, saved, ret);
            defined.retain(|k| other.contains(k));
            valid
        }
        Step::Drop => true,
        _ => false,
    })
}

struct Authentication<'a> {
    ret: &'a Ty,
    before: Code,
    init: &'a [Step],
    test: &'a Code,
    body: &'a Code,
    propagation: Code,
    saved: u32,
}

#[derive(Clone, Copy)]
enum Replay {
    Entry,
    Signature(u32),
    Witness,
}

impl<'a> Authentication<'a> {
    fn parse(sig: &'a Signature, m: &'a Method, plan: &Iteration) -> Res<(Self, &'a [Step])> {
        let (
            [(_, Ty::BytesN(32)), (_, list @ Ty::Vec(element)), (_, Ty::Vec(_))],
            Ty::Result(ok, error),
        ) = (&sig.args[..], &sig.ret)
        else {
            return Err(INVALID.into());
        };
        let mut before = prologue(sig);
        before.extend([Step::Get(0), Step::Set(3), Step::Get(1), Step::Set(4)]);
        let [Step::Block(helper), Step::Set(saved), ..] =
            m.code.strip_prefix(&before[..]).ok_or(INVALID)?
        else {
            return Err(INVALID.into());
        };
        let propagation = propagation(*saved, &sig.ret, error);
        let rest = m.code[before.len() + 1..]
            .strip_prefix(&propagation[..])
            .and_then(|s| s.strip_suffix(&success(&sig.ret)[..]))
            .ok_or(INVALID)?;
        let [prefix @ .., Step::Block(cycle), Step::Drop] =
            helper.strip_suffix(&success(&sig.ret)[..]).ok_or(INVALID)?
        else {
            return Err(INVALID.into());
        };
        let [Step::While(test, body)] = &cycle[..] else {
            return Err(INVALID.into());
        };
        let [Step::Block(work), tail @ ..] = &body[..] else {
            return Err(INVALID.into());
        };
        let work = work
            .strip_suffix(&[Step::Drop, Expr::void().code.remove(0)])
            .unwrap_or(work);
        let [checks @ .., Step::Call(host)] = work else {
            return Err(INVALID.into());
        };

        let (guard, init) = prefix.split_last_chunk::<5>().ok_or(INVALID)?;
        let empty = equal(length(4, element), Expr::literal(Ty::U32, 0));
        let mut start = Expr::literal(Ty::U32, 0).code;
        start.push(Step::Set(5));
        start.extend(length(4, element).code);
        start.push(Step::Set(6));
        let cursor = slot(5, Ty::U32);
        let condition = Expr::call(
            Op::Arithmetic("<".into()),
            vec![cursor.clone(), slot(6, Ty::U32)],
            Ty::Bool,
        );
        let mut advance = vec![Step::Drop];
        advance.extend(
            Expr::call(
                Op::Arithmetic("+".into()),
                vec![cursor, Expr::literal(Ty::U32, 1)],
                Ty::U32,
            )
            .code,
        );
        advance.push(Step::Set(5));
        advance.extend(Expr::void().code);
        if plan.collection != 1
            || **ok != Ty::Void
            || *saved < 7
            || m.locals.get(*saved as usize) != Some(&sig.ret)
            || m.locals.get(3..7) != Some(&[Ty::BytesN(32), list.clone(), Ty::U32, Ty::U32][..])
            || !guard
                .strip_suffix(&[Step::Drop])
                .is_some_and(|g| rejection(g, empty, &sig.ret, Step::Leave(0)))
            || init.as_slice() != start
            || *test != condition.code
            || tail != advance
            || host.op.category() != "validates"
            || host.ret != Ty::Void
            || !validation(checks, &mut BTreeSet::from([3, 4, 5]), *saved, &sig.ret)
        {
            return Err(INVALID.into());
        }
        Ok((
            Self {
                ret: &sig.ret,
                before,
                init: prefix,
                test,
                body,
                propagation,
                saved: *saved,
            },
            rest,
        ))
    }

    fn replay(&self, mode: Replay) -> Code {
        let mut code = self.before.clone();
        let mut helper = self.init.to_vec();
        let work = match mode {
            Replay::Entry => Expr::void().code,
            Replay::Witness => vec![Step::Bounded(self.test.clone(), self.body.clone(), 1)],
            Replay::Signature(index) => {
                let mut inner = vec![Step::Get(index), Step::Set(5)];
                let test = Expr {
                    ty: Ty::Bool,
                    code: self.test.clone(),
                };
                inner.extend(Expr::call(Op::Assert, vec![test], Ty::Void).code);
                inner.push(Step::Drop);
                inner.extend_from_slice(self.body);
                inner
            }
        };
        // Preserve both lexical labels even for a single iteration:
        // rejected credentials leave the helper at depth two.
        helper.push(Step::Block(work));
        helper.push(Step::Drop);
        helper.extend(success(self.ret));
        code.push(Step::Block(helper));
        code.extend_from_slice(&self.propagation);
        code
    }
}

pub(super) fn units<'a>(p: &Program, m: &'a Method, plan: &'a Iteration) -> Res<Vec<Unit<'a>>> {
    let sig = &p.defs.functions[&m.name];
    let (auth, rest) = Authentication::parse(sig, m, plan)?;
    let mut witness = m.clone();
    witness.iteration = None;
    witness.code = auth.replay(Replay::Witness);
    let mut entry = witness.clone();
    entry.code = auth.replay(Replay::Entry);
    let mut item = entry.clone();
    let temp = m.locals.len() as u32;
    item.locals.push(Ty::U32);
    item.code = vec![Step::Get(3), Step::Set(temp)];
    item.code.extend(auth.replay(Replay::Signature(temp)));
    item.rules = plan.rules.clone();
    let policy = if let Some(next) = plan.next.as_deref() {
        Some(policy::transition(
            p,
            m,
            next,
            rest,
            &auth,
            &mut entry,
            &mut witness,
        )?)
    } else {
        if !rest.is_empty() || auth.saved as usize + 1 != m.locals.len() {
            return Err(INVALID.into());
        }
        None
    };
    for unit in [&mut entry, &mut item, &mut witness] {
        unit.code.extend(success(&sig.ret));
    }
    Execution::run(p, &witness, None)?
        .require_fold_witness()
        .map_err(solve::explain)?;
    let mut phases = vec![
        Unit {
            method: Cow::Owned(entry),
            item: None,
            induction: vec![],
        },
        Unit {
            method: Cow::Owned(item),
            item: Some(&plan.index),
            induction: vec![],
        },
    ];
    phases.extend(policy);
    Ok(phases)
}
