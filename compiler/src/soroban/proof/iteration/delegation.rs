//! Decompose two passes over the signers attached to one SDK authorization.
//! This runs on the source IR and again on the instructions lifted from Wasm.
//! A successful invocation checks *all* memberships before forwarding any
//! authorization. A delegate may abort, so we prove the ordered requests,
//! never that the host will accept them.
use super::*;

const INVALID: &str = "expected an immutable delegated-signer snapshot, an empty-list rejection, a membership check for each signer, then delegate_auth for each signer and Ok(())";

use super::vector::*;

impl Pass<'_> {
    fn delegate(&self) -> Expr {
        slot(self.source + 3, Ty::Address)
    }

    fn checks_membership(&self, ret: &Ty) -> bool {
        let [_, Step::Call(Call {
            op: Op::Storage(key, _),
            ..
        }), ..] = self.work
        else {
            return false;
        };
        let has = Expr::call(
            Op::Storage(key.clone(), "has".into()),
            vec![self.delegate()],
            Ty::Bool,
        );
        rejection(
            self.work,
            equal(has, Expr::literal(Ty::Bool, 0)),
            ret,
            Step::Return,
        )
    }

    fn forwards(&self) -> bool {
        let request = Expr::call(
            Op::Host("delegate_account_auth".into()),
            vec![self.delegate()],
            Ty::Void,
        )
        .code;
        self.work == request
    }
}

pub(super) fn split(p: &Program, m: &Method, plan: &Iteration) -> Res<(Method, Method)> {
    let sig = &p.defs.functions[&m.name];
    let args = sig.args.len();
    let snapshot = plan.collection;
    let list = Ty::Vec(Box::new(Ty::Address));
    let mut expected = vec![list.clone()];
    for _ in 0..2 {
        expected.extend([list.clone(), Ty::U32, Ty::U32, Ty::Address]);
    }
    if snapshot as usize != args || m.locals.get(args..) != Some(&expected[..]) {
        return Err(INVALID.into());
    }
    let mut code = prologue(sig);
    let mut start = code.clone();
    start.extend(Iteration::delegated_signers().code);
    start.push(Step::Set(snapshot));
    let success = Expr::call(Op::Wrap, vec![Expr::void()], sig.ret.clone()).code;
    let middle = m
        .code
        .strip_prefix(&start[..])
        .and_then(|code| code.strip_suffix(&success[..]))
        .ok_or(INVALID)?;
    // Each header is the snapshot copy, zero cursor and saved length,
    // followed by the while and the discarded unit result.
    let (prefix, second) = middle.split_last_chunk::<9>().ok_or(INVALID)?;
    let (guard, first) = prefix.split_last_chunk::<9>().ok_or(INVALID)?;
    let test = equal(length(snapshot, &Ty::Address), Expr::literal(Ty::U32, 0));
    let check = Pass::parse(first, snapshot, snapshot + 1, &Ty::Address).map_err(|_| INVALID)?;
    let forward = Pass::parse(second, snapshot, snapshot + 5, &Ty::Address).map_err(|_| INVALID)?;
    if !guard
        .strip_suffix(&[Step::Drop])
        .is_some_and(|g| rejection(g, test, &sig.ret, Step::Return))
        || !check.checks_membership(&sig.ret)
        || !forward.forwards()
    {
        return Err(INVALID.into());
    }

    // Save the arbitrary proof index before the snapshot reuses that
    // scratch slot. Replay the two *original* bodies at this same index.
    // Their only effects are a read followed by one authorization, so
    // no other index can change the membership decision used here.
    for pass in [&check, &forward] {
        code.extend([Step::Get(snapshot), Step::Set(pass.source + 1)]);
    }
    code.extend(Iteration::delegated_signers().code);
    code.push(Step::Set(snapshot));
    code.extend_from_slice(guard);
    check.replay(&mut code, snapshot);
    forward.replay(&mut code, snapshot);
    code.extend_from_slice(&success);
    let mut entry = m.clone();
    entry.iteration = None;
    entry.code = start;
    entry.code.extend_from_slice(guard);
    entry.code.extend(success);
    let item = Method {
        name: m.name.clone(),
        locals: m.locals.clone(),
        rules: plan.rules.clone(),
        code,
        iteration: None,
        sum_source: None,
    };
    Ok((entry, item))
}
