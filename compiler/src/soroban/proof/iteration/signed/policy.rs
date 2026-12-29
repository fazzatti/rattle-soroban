//! A second, separately indexed context fold. The local SDK map is the
//! only carried state. Expose its pre- and post-step observations to the
//! specification, together with an arbitrary key (including other keys).
use super::*;

const SHAPE: &str = "expected an immutable setup, a new map and a context iterator propagating the policy helper's result";

// No branch may retain a scratch value from the preceding iteration.
// The map alone crosses a back edge. Helpers may leave their own result
// block, but cannot escape the fold or suppress a later context.
fn closed(
    code: &[Step],
    defined: &mut BTreeSet<u32>,
    scratch: std::ops::Range<u32>,
    map: Option<(u32, &Ty)>,
) -> bool {
    code.iter().enumerate().all(|(i, s)| match s {
        Step::Get(k) => defined.contains(k),
        Step::Set(k) if scratch.contains(k) || map.is_some_and(|(slot, _)| *k == slot) => {
            defined.insert(*k);
            true
        }
        Step::If(a, b) => {
            let mut other = defined.clone();
            let valid = closed(a, defined, scratch.clone(), map)
                && closed(b, &mut other, scratch.clone(), map);
            defined.retain(|k| other.contains(k));
            valid
        }
        Step::Leave(0) => map
            .is_some_and(|(_, result)| i + 1 == code.len() && typed_exit(&code[..i], result, true)),
        Step::Drop => true,
        Step::Call(c) => match &c.op {
            Op::Host(id) | Op::ExplicitHost(id) => matches!(
                id.as_str(),
                "get_current_contract_address"
                    | "vec_get"
                    | "vec_len"
                    | "map_has"
                    | "map_get"
                    | "map_put"
            ),
            Op::Storage(_, op) => matches!(op.as_str(), "has" | "get" | "lookup" | "get_or"),
            Op::Optional(Optional::Lookup(id, _)) => matches!(id.as_str(), "map_get" | "vec_get"),
            Op::Arithmetic(_)
            | Op::Field(_)
            | Op::Literal(_)
            | Op::Data(_)
            | Op::Convert
            | Op::Accepts(_)
            | Op::MakeError(_)
            | Op::Assert
            | Op::IsSome
            | Op::Unwrap
            | Op::Or
            | Op::Wrap
            | Op::Failure => true,
            _ => false,
        },
        _ => false,
    })
}

fn base(p: &Program, m: &Method, new: &Step, key: &Ty) -> Res<Vec<(&'static str, Bool)>> {
    let mut x = Execution::new(p, m, None, None);
    let start = x.spec(std::slice::from_ref(new), Phase::Body)?;
    let observed = x.fresh(key, "observed_key");
    let has = x.collection(
        "map_has",
        &[start[0].clone(), observed],
        &Ty::Bool,
        &boolean(true),
    );
    let violation = all(&x.domain)
        .implies(all(&[
            all(&x.guards),
            collections::len(&start[0]).eq(0),
            has.test().not(),
        ]))
        .not();
    solve::require_induction("empty_map", &violation).map_err(solve::explain)?;
    Ok(vec![("empty_map", violation)])
}

pub(super) fn transition<'a>(
    p: &Program,
    m: &'a Method,
    plan: &'a Iteration,
    rest: &[Step],
    auth: &Authentication<'_>,
    entry: &mut Method,
    witness: &mut Method,
) -> Res<Unit<'a>> {
    let sig = &p.defs.functions[&m.name];
    let (
        Traversal::Policy {
            map: ty @ Ty::Map(key, _),
            slot: None,
        },
        Ty::Vec(context),
        Ty::Result(_, err),
    ) = (&plan.kind, &sig.args[2].1, &sig.ret)
    else {
        return Err(SHAPE.into());
    };
    let (setup, cycle) = rest.split_last_chunk::<9>().ok_or(SHAPE)?;
    let [prelude @ .., new, Step::Set(map)] = setup else {
        return Err(SHAPE.into());
    };
    let end = m.locals.len() as u32 - 1;
    if plan.collection != 2
        || *map <= auth.saved
        || map.checked_add(5).is_none_or(|i| i > end)
        || m.locals.get(*map as usize) != Some(ty)
        || m.locals.get(*map as usize + 1..*map as usize + 5)
            != Some(&[sig.args[2].1.clone(), Ty::U32, Ty::U32, *context.clone()][..])
        || m.locals.last() != Some(&sig.ret)
        || *new != Expr::call(Op::Host("map_new".into()), vec![], ty.clone()).code[0]
    {
        return Err(SHAPE.into());
    }
    let pass = Pass::parse(cycle, plan.collection, map + 1, context).map_err(|_| SHAPE)?;
    let mut propagate = propagation(end, &sig.ret, err);
    // Pass::parse strips the terminal semicolon's drop/void pair.
    propagate.pop();
    let [params @ .., Step::Block(helper)] = pass.work.strip_suffix(&propagate[..]).ok_or(SHAPE)?
    else {
        return Err(SHAPE.into());
    };
    let mut defined = BTreeSet::from([0, 1, 2]);
    if !closed(prelude, &mut defined, auth.saved + 1..*map, None) {
        return Err(SHAPE.into());
    }
    defined.extend([*map, map + 4]);
    let scratch = map + 5..end;
    if !closed(params, &mut defined, scratch.clone(), None)
        || !helper.ends_with(&success(&sig.ret))
        || !closed(helper, &mut defined, scratch, Some((*map, &sig.ret)))
    {
        return Err(SHAPE.into());
    }

    // Require one concrete, successful invocation with a credential
    // and a context. This existential witness never bounds a proof.
    witness.code.extend_from_slice(setup);
    witness.code.extend_from_slice(&cycle[..7]);
    witness.code.extend(
        Expr::call(
            Op::Assert,
            vec![equal(slot(map + 3, Ty::U32), Expr::literal(Ty::U32, 1))],
            Ty::Void,
        )
        .code,
    );
    witness.code.push(Step::Drop);
    witness
        .code
        .push(Step::Bounded(pass.test.clone(), pass.body.clone(), 1));
    witness.code.push(Step::Drop);
    entry.code.extend_from_slice(setup);

    // Re-enter each context with arbitrary predecessor state. The map
    // seed is separately proved empty and the general step even covers
    // unreachable predecessors. Original block exits remain in place.
    let mut item = entry.clone();
    let index = m.locals.len() as u32;
    item.locals.extend([Ty::U32, ty.clone()]);
    item.code = vec![
        Step::Get(3),
        Step::Set(index),
        Step::Get(4),
        Step::Set(index + 1),
    ];
    item.code.extend_from_slice(&entry.code);
    item.code.extend([
        Step::Get(index),
        Step::Set(map + 2),
        Step::Get(index + 1),
        Step::Set(*map),
    ]);
    pass.replay(&mut item.code, plan.collection);
    item.code.extend(success(&sig.ret));
    item.rules = plan.rules.clone();
    item.iteration = Some(Iteration {
        kind: Traversal::Policy {
            map: ty.clone(),
            slot: Some(*map),
        },
        ..plan.clone()
    });
    Ok(Unit {
        method: Cow::Owned(item),
        item: Some(&plan.index),
        induction: base(p, m, new, key)?,
    })
}
