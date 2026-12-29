//! A single forward SDK vector fold with an opaque, fixed-size result.
//! A successful iteration changes only the cursor, the accumulator and
//! dead scratch. This proves frame and control properties without making
//! any assumption about the contents of an SDK response.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::soroban::proof) struct Fold<'a> {
    at: usize,
    init: &'a [Step],
    test: &'a Code,
    body: &'a Code,
    source: u32,
    vector: u32,
    index: u32,
    bound: u32,
    total: u32,
}

pub(in crate::soroban::proof) fn opaque(c: &Call) -> bool {
    matches!(&c.op, Op::Host(id) if matches!(id.as_str(), "compute_hash_sha256" | "compute_hash_keccak256"))
        && c.args == [Ty::Bytes]
        && c.ret == Ty::BytesN(32)
}

// Do not accept arbitrary hosts, even when their results are dropped.
// Local byte operations may trap. They do not change other objects.
fn local(c: &Call) -> bool {
    use Ty::*;
    match &c.op {
        Op::Host(id) | Op::ExplicitHost(id) => matches!(
            (id.as_str(), c.args.as_slice(), &c.ret),
            ("bytes_slice", [Bytes | BytesN(_), U32, U32], Bytes)
                | ("bytes_append", [Bytes, Bytes], Bytes)
                | ("bytes_len", [Bytes | BytesN(_)], U32)
        ),
        // A complete fixed byte snapshot leaves every byte and the
        // width unchanged. This expression admits no handle observers.
        Op::FreshBytes => {
            c.args.as_slice() == std::slice::from_ref(&c.ret)
                && matches!(&c.ret, Array(item, _) if **item == U8)
        }
        Op::Representation
        | Op::Convert
        | Op::Assert
        | Op::Literal(_)
        | Op::Data(_)
        | Op::Arithmetic(_)
        | Op::Pack(_)
        | Op::Field(_) => true,
        _ => false,
    }
}

// Every scratch read is preceded by a write in this iteration on every
// arm. Only the item and the previous accumulator enter the expression.
fn expression(code: &[Step], item: u32, defined: &mut BTreeSet<u32>, high: &mut u32) -> bool {
    code.iter().all(|step| match step {
        Step::Get(i) => defined.contains(i),
        Step::Set(i) if *i > item => {
            *high = (*high).max(*i);
            defined.insert(*i);
            true
        }
        Step::Call(c) => local(c),
        Step::Drop => true,
        Step::If(a, b) => {
            let mut other = defined.clone();
            let valid = expression(a, item, defined, high) && expression(b, item, &mut other, high);
            defined.retain(|k| other.contains(k));
            valid
        }
        _ => false,
    })
}

// The runtime prefix and suffix are executed normally. Neither may touch
// the loop's private slots, including through a conditional expression.
pub(super) fn separate(code: &[Step], hidden: &std::ops::RangeInclusive<u32>, input: u32) -> bool {
    code.iter().all(|step| match step {
        Step::Set(i) if *i == input => false,
        Step::Get(i) | Step::Set(i) => !hidden.contains(i),
        Step::If(a, b) => separate(a, hidden, input) && separate(b, hidden, input),
        Step::Block(body) => separate(body, hidden, input),
        Step::While(..) | Step::Bounded(..) => false,
        _ => true,
    })
}

pub(in crate::soroban::proof) fn recognize<'a>(p: &Program, m: &'a Method) -> Option<Fold<'a>> {
    let at = m.code.iter().position(|s| matches!(s, Step::While(..)))?;
    let [Step::While(test, body), Step::Drop, suffix @ ..] = &m.code[at..] else {
        return None;
    };
    let sig = p.defs.functions.get(&m.name)?;
    let prelude = m.code[..at].strip_prefix(&prologue(sig)[..])?;
    let [before @ .., Step::Set(total), Step::Get(source), Step::Set(vector), zero, Step::Set(index), Step::Get(saved), len, Step::Set(bound)] =
        prelude
    else {
        return None;
    };
    let (_, ty @ Ty::Vec(element)) = sig.args.get(*source as usize)? else {
        return None;
    };
    let item = bound.checked_add(1)?;
    let slot = |i| Expr::one(Ty::U32, Step::Get(i));
    let snapshot = || Expr::one(ty.clone(), Step::Get(*vector));
    let length = Expr::call(Op::Host("vec_len".into()), vec![snapshot()], Ty::U32);
    let compare = Expr::call(
        Op::Arithmetic("<".into()),
        vec![slot(*index), slot(*bound)],
        Ty::Bool,
    );
    if (*total as usize) < sig.args.len()
        || total.checked_add(1) != Some(*vector)
        || vector.checked_add(1) != Some(*index)
        || index.checked_add(1) != Some(*bound)
        || saved != vector
        || m.locals.get(*total as usize) != Some(&Ty::BytesN(32))
        || m.locals.get(*vector as usize) != Some(ty)
        || m.locals.get(*index as usize) != Some(&Ty::U32)
        || m.locals.get(*bound as usize) != Some(&Ty::U32)
        || m.locals.get(item as usize) != Some(element)
        || zero != &Expr::literal(Ty::U32, 0).code[0]
        || len != &length.code[1]
        || *test != compare.code
        || !separate(before, &(*total..=u32::MAX), *source)
    {
        return None;
    }
    let mut fetch = Expr::call(
        Op::Host("vec_get".into()),
        vec![snapshot(), slot(*index)],
        *element.clone(),
    )
    .code;
    fetch.push(Step::Set(item));
    let mut tail = vec![Step::Set(*total)];
    for _ in 0..2 {
        tail.extend(Expr::void().code);
        tail.push(Step::Drop);
    }
    tail.extend(
        Expr::call(
            Op::Arithmetic("+".into()),
            vec![slot(*index), Expr::literal(Ty::U32, 1)],
            Ty::U32,
        )
        .code,
    );
    tail.push(Step::Set(*index));
    tail.extend(Expr::void().code);
    let update = body.strip_prefix(&fetch[..])?.strip_suffix(&tail[..])?;
    let [value @ .., Step::Call(host)] = update else {
        return None;
    };
    let mut high = item;
    if !opaque(host)
        || !value.contains(&Step::Get(*total))
        || !value.contains(&Step::Get(item))
        || !expression(value, item, &mut BTreeSet::from([*total, item]), &mut high)
        || high as usize >= m.locals.len()
        || !separate(suffix, &(*vector..=high), *source)
    {
        return None;
    }
    Some(Fold {
        at,
        init: &m.code[at - 7..at],
        test,
        body,
        source: *source,
        vector: *vector,
        index: *index,
        bound: *bound,
        total: *total,
    })
}

impl Fold<'_> {
    fn prove(&self, p: &Program, m: &Method) -> Res<Vec<(&'static str, Bool)>> {
        let mut obligations = vec![];
        let mut prove = |label: &'static str, holds: Bool| -> Res<()> {
            let violation = holds.not();
            solve::require_induction(label, &violation).map_err(|e| e.to_string())?;
            obligations.push((label, violation));
            Ok(())
        };
        let mut x = Execution::new(p, m, None, None);
        let vector = x.input(
            &m.locals[self.source as usize],
            Int::new_const("fold_input"),
        );
        let n = collections::len(&vector);
        let seed = x.input(&m.locals[self.total as usize], Int::new_const("fold_seed"));
        let mut start = vec![Value::void(); m.locals.len()];
        start[self.source as usize] = vector.clone();
        start[self.total as usize] = seed.clone();
        x.args = start.clone();
        let observe = [
            Step::Get(self.index),
            Step::Get(self.bound),
            Step::Get(self.vector),
            Step::Get(self.total),
        ];
        let mut initial = self.init.to_vec();
        initial.extend_from_slice(&observe);
        let base = x.spec(&initial, Phase::Body)?;
        let domain = all(&x.domain);
        prove(
            "base",
            domain.implies(all(&[
                all(&x.guards),
                base[0].raw.eq(0),
                base[1].raw.eq(&n),
                base[2].eq(&vector),
                base[3].eq(&seed),
            ])),
        )?;

        let i = Int::new_const("fold_cursor");
        start[self.vector as usize] = vector.clone();
        start[self.index as usize] = Value::atom(Ty::U32, i.clone());
        start[self.bound as usize] = Value::atom(Ty::U32, n.clone());
        x.args = start;
        let invariant = all(&[domain, i.ge(0), i.le(&n)]);
        let enter = x.spec(self.test, Phase::Body)?[0].test();
        prove(
            "test",
            invariant.implies(all(&[all(&x.guards), enter.eq(i.lt(&n))])),
        )?;
        prove(
            "exit",
            all(&[invariant.clone(), enter.not()]).implies(i.eq(&n)),
        )?;

        let mut step = self.body.clone();
        step.push(Step::Drop);
        step.extend(observe);
        let item = self.bound + 1;
        step.extend([Step::Get(item), Step::Get(self.source)]);
        let after = x.spec(&step, Phase::Body)?;
        let next = &after[0].raw;
        // A permanently failing body would make both induction checks
        // vacuous even if the empty vector is a successful invocation.
        x.premises.extend([invariant.clone(), enter.clone()]);
        x.require_fold_witness().map_err(|e| e.to_string())?;
        let (_, selected) = vector_read(
            &vector,
            &Value::atom(Ty::U32, i.clone()),
            &m.locals[item as usize],
        );
        // No assumptions about a host result. A trap ends this path.
        // Every completing step decreases n-i and restores the frame.
        let active = all(&[invariant, enter, all(&x.domain), all(&x.guards)]);
        prove(
            "step",
            active.implies(all(&[
                next.eq(&i + 1),
                next.le(&n),
                (&n - next).lt(&n - &i),
            ])),
        )?;
        prove(
            "frame",
            active.implies(all(&[
                after[1].raw.eq(&n),
                after[2].eq(&vector),
                after[4].eq(&selected),
                after[5].eq(&vector),
                boolean(after[3].ty == seed.ty && x.effects.is_empty()),
            ])),
        )?;
        Ok(obligations)
    }
}

pub(super) fn induction(p: &Program, m: &Method) -> Res<Vec<(&'static str, Bool)>> {
    let Some(plan) = recognize(p, m) else {
        return Ok(vec![]);
    };
    // Bounded executes the original guard again after the body and rejects
    // a second iteration. This is an existential check only, on both source
    // and lifted code. It never bounds the universal proof below.
    let mut witness = m.clone();
    witness.code[plan.at] = Step::Bounded(plan.test.clone(), plan.body.clone(), 1);
    Execution::run(p, &witness, None)?
        .require_fold_witness()
        .map_err(|e| e.to_string())?;
    plan.prove(p, m)
}

// Retain the exact seed for the empty case. Execute the actual last step
// on the seed when n=1 and an arbitrary typed predecessor otherwise.
// Unknown completion includes any failure of a skipped prefix or SDK call.
pub(in crate::soroban::proof) fn resume(
    x: &mut Execution<'_>,
    frame: &mut Frame,
    step: &Step,
) -> Res<Value> {
    let plan = x
        .fold
        .filter(|plan| {
            x.phase == Phase::Body
                && x.stack.len() == 1
                && std::ptr::eq(&x.method.code[plan.at], step)
        })
        .ok_or("verification requires a finite loop bound")?;
    let bound = frame.locals[plan.bound as usize].clone();
    let total = plan.total as usize;
    let seed = frame.locals[total].clone();
    let nonempty = bound.raw.gt(0);
    let active = all(&[frame.live.clone(), nonempty.clone()]);
    let completed = x.fresh(&Ty::Bool, "fold_completed");
    x.guard(
        &all(&[frame.live.clone(), bound.raw.gt(1)]),
        completed.test(),
    );
    let mut last = Frame {
        locals: frame.locals.clone(),
        live: active,
        returned: vec![],
        departures: vec![],
    };
    let prior = x.fresh(&seed.ty, "fold_predecessor");
    last.locals[total] = Value::choose(&bound.raw.le(1), &seed, &prior);
    last.locals[plan.index as usize] =
        Value::atom(Ty::U32, nonempty.ite(&(&bound.raw - 1), &Int::from(0)));
    let first = x.domain.len();
    x.block(plan.body, &mut last)?;
    // A value observed only inside the loop must not constrain an
    // empty vector, or a path that returned from the prelude.
    for fact in &mut x.domain[first..] {
        *fact = last.live.implies(&*fact);
    }
    frame.locals[total] = Value::branch(&nonempty, &last.locals[total], &seed);
    frame.locals[plan.index as usize] = bound;
    Ok(Value::void())
}

#[cfg(test)]
#[path = "../../../../tests/internal/fold.rs"]
mod tests;
