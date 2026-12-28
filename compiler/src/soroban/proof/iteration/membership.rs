//! Count new members of an SDK table. The input can contain duplicates
//! and the table need not start empty. Neither the caller nor a claim may
//! assume one insertion per position. The saved count is established by
//! the transition relation below, independently of the user's rules.
use super::vector::*;
use super::*;

#[cfg(test)]
#[path = "../../../../tests/internal/membership.rs"]
mod tests;

const INVALID: &str = "expected a nonempty vector check, one insertion and count increment per missing member, then a separate count write and Ok(())";

fn compare(left: u32, right: Expr) -> Code {
    let le = Expr::call(
        Op::Arithmetic("<=".into()),
        vec![slot(left, Ty::U32), right],
        Ty::Bool,
    );
    let mut code = Expr::call(Op::Assert, vec![le], Ty::Void).code;
    code.push(Step::Drop);
    code
}

// Cross-phase storage observations would need the entire loop history.
// A claim on the total may observe only the saved count. An item claim
// describes the current step and may observe only the membership table.
fn isolated(rules: &[Rule], key: &str) -> bool {
    fn valid(code: &[Step], key: &str) -> bool {
        code.iter().all(|s| match s {
            Step::Call(Call {
                op: Op::Storage(k, _),
                ..
            }) => k == key,
            Step::If(a, b) => valid(a, key) && valid(b, key),
            Step::Invoke(_)
            | Step::Old(_)
            | Step::Block(_)
            | Step::Bounded(..)
            | Step::While(..) => false,
            _ => true,
        })
    }
    rules.iter().all(|r| {
        std::iter::once(&r.condition)
            .chain(&r.limits)
            .all(|s| valid(s, key))
            && r.effects
                .iter()
                .all(|e| valid(&e.when, key) && valid(&e.args, key))
    })
}

struct Insertion<'a> {
    pass: Pass<'a>,
    marker: &'a str,
    element: &'a Ty,
    collection: u32,
    total: u32,
}

impl Insertion<'_> {
    // The variant is first bound to an immutable local. Its payload
    // then supplies both the membership test and the conditional write.
    fn expected(&self, variant: &str, key: &Ty) -> Code {
        let op = |id: &str| Op::Storage(self.marker.into(), id.into());
        let mut work = Expr::call(
            Op::Variant(variant.into()),
            vec![slot(self.total + 4, self.element.clone())],
            key.clone(),
        )
        .code;
        work.push(Step::Set(self.total + 5));
        let payload = Expr::call(
            Op::Field("1".into()),
            vec![slot(self.total + 5, key.clone())],
            self.element.clone(),
        );
        let has = Expr::call(op("has"), vec![payload.clone()], Ty::Bool);
        work.extend(equal(has, Expr::literal(Ty::Bool, 0)).code);
        let mut insert = Expr::call(op("set"), vec![payload, Expr::void()], Ty::Void).code;
        insert.push(Step::Drop);
        insert.extend(
            Expr::call(
                Op::Arithmetic("+".into()),
                vec![slot(self.total, Ty::U32), Expr::literal(Ty::U32, 1)],
                Ty::U32,
            )
            .code,
        );
        insert.push(Step::Set(self.total));
        insert.extend(Expr::void().code);
        insert.push(Step::Drop);
        insert.extend(Expr::void().code);
        work.push(Step::If(insert, Expr::void().code));
        work
    }

    fn induction(&self, p: &Program, m: &Method, init: &[Step]) -> Res<Vec<(&'static str, Bool)>> {
        let mut obligations = vec![];
        let mut prove = |label: &'static str, holds: Bool| -> Res<()> {
            let violation = holds.not();
            solve::require_induction(label, &violation).map_err(solve::explain)?;
            obligations.push((label, violation));
            Ok(())
        };
        let mut x = Execution::new(p, m, None, None);
        let seq = self.pass.source;
        let (cursor, bound, item) = (seq + 1, seq + 2, seq + 3);
        let list = x.input(&m.locals[seq as usize], Int::new_const("members"));
        let n = collections::len(&list);
        x.args = vec![Value::void(); m.locals.len()];
        x.args[self.collection as usize] = list.clone();
        let observe = [
            Step::Get(cursor),
            Step::Get(bound),
            Step::Get(self.total),
            Step::Get(seq),
        ];
        let mut base = init.to_vec();
        base.extend_from_slice(&observe);
        let start = x.spec(&base, Phase::Body)?;
        prove(
            "base",
            all(&x.domain).implies(all(&[
                all(&x.guards),
                start[0].raw.eq(0),
                start[1].raw.eq(&n),
                start[2].raw.eq(0),
                start[3].eq(&list),
            ])),
        )?;

        let i = Int::new_const("position");
        let c = Int::new_const("added");
        x.args[seq as usize] = list.clone();
        x.args[cursor as usize] = Value::atom(Ty::U32, i.clone());
        x.args[bound as usize] = Value::atom(Ty::U32, n.clone());
        x.args[self.total as usize] = Value::atom(Ty::U32, c.clone());
        let invariant = all(&[all(&x.domain), i.le(&n), c.ge(0), c.le(&i)]);
        let enter = x.spec(self.pass.test, Phase::Body)?[0].test();
        let active = all(&[invariant.clone(), enter.clone()]);
        let max = u32::MAX as i64;
        prove(
            "test",
            invariant.implies(all(&[all(&x.guards), enter.eq(i.lt(&n))])),
        )?;
        prove(
            "exit",
            all(&[invariant, enter.not()]).implies(all(&[i.eq(&n), c.le(&n)])),
        )?;
        prove(
            "increments",
            active.implies(all(&[(&c + 1i64).le(max), (&i + 1i64).le(max)])),
        )?;

        let mut step = self.pass.body.clone();
        step.push(Step::Drop);
        step.extend_from_slice(&observe);
        step.push(Step::Get(item));
        let next = x.spec(&step, Phase::Body)?;
        let key = &next[4];
        x.args[item as usize] = key.clone();
        let query = |k| {
            Expr::call(
                Op::Storage(self.marker.into(), "has".into()),
                vec![slot(k, self.element.clone())],
                Ty::Bool,
            )
            .code
        };
        let present = x.spec(&query(item), Phase::Before)?[0].test();
        // Observe an arbitrary key, including keys different from this
        // position. A repeated key must see the earlier marker.
        let observer = x.input(self.element, Int::new_const("observed_member"));
        let lookup = query(x.args.len() as u32);
        x.args.push(observer.clone());
        let before = x.spec(&lookup, Phase::Before)?[0].test();
        let after = x.spec(&lookup, Phase::After)?[0].test();
        let success = all(&[active, all(&x.domain), all(&x.guards)]);
        prove(
            "membership",
            success.implies(all(&[
                after.eq(any(&[before, observer.eq(key)])),
                x.effects[0].active.clone(),
                x.effects[1].active.eq(present.not()),
                x.effects[0].args[0].eq(key),
                x.effects[1].args[0].eq(key),
            ])),
        )?;
        let index = &next[0].raw;
        let total = &next[2].raw;
        prove(
            "count",
            success.implies(all(&[
                index.eq(&i + 1),
                next[1].raw.eq(&n),
                next[3].eq(&list),
                total.eq(present.ite(&c, &(&c + 1))),
                total.le(index),
                total.ge(0),
                index.le(&n),
                (&n - index).lt(&n - &i),
            ])),
        )?;
        Ok(obligations)
    }
}

pub(super) fn units<'a>(p: &Program, m: &'a Method, plan: &'a Iteration) -> Res<[Unit<'a>; 2]> {
    let sig = &p.defs.functions[&m.name];
    let Some((_, list @ Ty::Vec(element))) = sig.args.get(plan.collection as usize) else {
        return Err(INVALID.into());
    };
    let total = sig.args.len() as u32;
    let scratch = m.locals.get(total as usize..).ok_or(INVALID)?;
    let [Ty::U32, snapshot, Ty::U32, Ty::U32, member, key @ Ty::Named(_)] = scratch else {
        return Err(INVALID.into());
    };
    let check = prologue(sig);
    let success = Expr::call(Op::Wrap, vec![Expr::void()], sig.ret.clone()).code;
    let present = m
        .code
        .strip_prefix(&check[..])
        .and_then(|s| s.strip_suffix(&success[..]))
        .ok_or(INVALID)?;
    let (body, commit) = present.split_last_chunk::<3>().ok_or(INVALID)?;
    let [_, Step::Call(Call {
        op: Op::Storage(count, _),
        ..
    }), _] = commit
    else {
        return Err(INVALID.into());
    };
    let mut save = Expr::call(
        Op::Storage(count.clone(), "set".into()),
        vec![slot(total, Ty::U32)],
        Ty::Void,
    )
    .code;
    save.push(Step::Drop);
    let (begin, cycle) = body.split_last_chunk::<9>().ok_or(INVALID)?;
    let pass = Pass::parse(cycle, plan.collection, total + 1, element).map_err(|_| INVALID)?;
    let [_, _, _, _, _, Step::Call(Call {
        op: Op::Storage(marker, _),
        ..
    }), ..] = pass.work
    else {
        return Err(INVALID.into());
    };
    let insertion = Insertion {
        pass,
        marker,
        element,
        collection: plan.collection,
        total,
    };
    let (
        Some(Slot {
            layout: KeyLayout::Tagged(variant),
            keys,
            value: Ty::Void,
            ..
        }),
        Some(Slot {
            layout: KeyLayout::Tagged(_),
            keys: scalar,
            value: Ty::U32,
            ..
        }),
    ) = (p.defs.storage.get(marker), p.defs.storage.get(count))
    else {
        return Err(INVALID.into());
    };
    let (guard, init) = begin.split_last_chunk::<2>().ok_or(INVALID)?;
    let empty = equal(length(plan.collection, element), Expr::literal(Ty::U32, 0));
    if snapshot != list
        || member != element.as_ref()
        || keys.as_slice() != std::slice::from_ref(member)
        || !scalar.is_empty()
        || !guard
            .strip_suffix(&[Step::Drop])
            .is_some_and(|g| rejection(g, empty, &sig.ret, Step::Return))
        || *init != [Expr::literal(Ty::U32, 0).code.remove(0), Step::Set(total)]
        || insertion.pass.work != insertion.expected(variant, key)
        || commit.as_slice() != save
    {
        return Err(INVALID.into());
    }
    if !isolated(&m.rules, count) || !isolated(&plan.rules, marker) {
        return Err(
            "membership rules may observe only the count at exit and the marker table per item"
                .into(),
        );
    }

    let mut witness = m.clone();
    witness.iteration = None;
    let at = check.len() + begin.len() + 7;
    witness.code[at] = Step::Bounded(insertion.pass.test.clone(), insertion.pass.body.clone(), 1);
    Execution::run(p, &witness, None)?
        .require_fold_witness()
        .map_err(solve::explain)?;
    let mut initialization = init.to_vec();
    initialization.extend_from_slice(&cycle[..7]);
    let induction = insertion.induction(p, m, &initialization)?;

    // Execution supplies an arbitrary count after the proof inputs.
    // Only the established invariant constrains it, never a user premise.
    let mut entry = m.clone();
    entry.code = check.clone();
    entry.code.extend_from_slice(guard);
    entry
        .code
        .extend(compare(total, length(plan.collection, element)));
    entry.code.extend(save);
    entry.code.extend_from_slice(&success);
    let mut item = m.clone();
    item.rules = plan.rules.clone();
    item.code = check;
    item.code.extend([
        Step::Get(total),
        Step::Set(total + 2),
        Step::Get(total + 1),
        Step::Set(total),
    ]);
    item.code.extend(compare(total, slot(total + 2, Ty::U32)));
    insertion.pass.replay(&mut item.code, plan.collection);
    item.code.extend(success);
    Ok([
        Unit {
            method: Cow::Owned(entry),
            item: None,
            induction,
        },
        Unit {
            method: Cow::Owned(item),
            item: Some(&plan.index),
            induction: vec![],
        },
    ])
}
