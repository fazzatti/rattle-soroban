//! Prove an exact unsigned range reduction before using its closed form.
//! This runs on both source IR and decoded guest code. In each pass the
//! ordinary symbolic interpreter executes the initializer, test, one
//! arbitrary step and the proposed summary without any user premises.
use super::*;
use z3::{Params, Solver};

struct Sum<'a> {
    ty: &'a Ty,
    wide: Ty,
    index: u32,
    bound: u32,
    total: u32,
    init: &'a [Step],
    test: &'a [Step],
    body: &'a [Step],
}

// Only the complete pure reduction is eligible. The range forwarder
// captures the endpoints before initializing the accumulator and copies
// the cursor into the element binding. A direct range needs no such copy.
fn recognize<'a>(signature: &'a Signature, method: &'a Method) -> Option<Sum<'a>> {
    let source = method.sum_source.as_ref().unwrap_or(&method.code);
    let [init @ .., Step::While(test, body), Step::Drop, Step::Get(total)] = &source[..] else {
        return None;
    };
    let [(_, ty)] = &signature.args[..] else {
        return None;
    };
    let wide = match ty {
        Ty::U32 => Ty::U64,
        Ty::U64 => Ty::U128,
        _ => return None,
    };
    let [Step::Get(index), Step::Get(bound), _] = &test[..] else {
        return None;
    };
    let get = |k| Expr::one(ty.clone(), Step::Get(k));
    let zero = Expr::literal(ty.clone(), 0).code.remove(0);
    let mut locals = BTreeSet::from([0, *index, *bound, *total]);
    if locals.len() != 4 {
        return None;
    }
    let mut start = prologue(signature);
    let mut step = vec![];
    let mut push = |slot, value| start.extend([value, Step::Set(slot)]);
    let copy = if let [Step::Get(_), Step::Set(copy), ..] = &body[..] {
        if !locals.insert(*copy) {
            return None;
        }
        push(*index, zero.clone());
        push(*bound, Step::Get(0));
        push(*total, zero);
        step.extend([Step::Get(*index), Step::Set(*copy)]);
        *copy
    } else {
        push(*total, zero.clone());
        push(*index, zero);
        push(*bound, Step::Get(0));
        *index
    };
    if locals
        .iter()
        .any(|k| method.locals.get(*k as usize) != Some(ty))
        || signature.ret != *ty
        || init != start
    {
        return None;
    }
    let compare = Expr::call(
        Op::Arithmetic("<".into()),
        vec![get(*index), get(*bound)],
        Ty::Bool,
    );
    let add = |slot, rhs| Expr::call(Op::Arithmetic("+".into()), vec![get(slot), rhs], ty.clone());
    step.extend(add(*total, get(copy)).code);
    step.push(Step::Set(*total));
    for _ in 0..2 {
        step.extend(Expr::void().code);
        step.push(Step::Drop);
    }
    step.extend(add(*index, Expr::literal(ty.clone(), 1)).code);
    step.push(Step::Set(*index));
    step.extend(Expr::void().code);
    if *test != compare.code || *body != step {
        return None;
    }
    Some(Sum {
        ty,
        wide,
        index: *index,
        bound: *bound,
        total: *total,
        init,
        test,
        body,
    })
}

// Read the exact result and all checked-operation guards of a pure
// fragment. The structural match rules out effects and other exits.
fn run<const N: usize>(
    p: &Program,
    m: &Method,
    locals: Vec<Value>,
    code: &[Step],
) -> Res<([Int; N], Bool)> {
    let mut execution = Execution::new(p, m, None, None);
    execution.args = locals;
    let values = execution.spec(code, Phase::Body)?;
    let values: [Value; N] = values
        .try_into()
        .map_err(|_| "unexpected range reduction stack")?;
    Ok((values.map(|v| v.raw), all(&execution.guards)))
}

fn discharge(label: &str, violation: &Bool) -> crate::verifier::Result<()> {
    let solver = Solver::new();
    let mut params = Params::new();
    params.set_u32("timeout", 10_000);
    solver.set_params(&params)?;
    solver.assert(violation);
    if crate::verifier::satisfiable(&solver, label)? {
        return Err(format!("could not prove unsigned range sum {label}").into());
    }
    Ok(())
}

impl Sum<'_> {
    fn candidate(&self, signature: &Signature) -> Code {
        // n*n fits in twice the width, including n = MAX. Subtract n
        // after multiplying to avoid n-1 at zero. The final conversion
        // must be checked since the original addition can overflow.
        let input = Expr::one(self.ty.clone(), Step::Get(0));
        let n = Expr::call(Op::Convert, vec![input], self.wide.clone());
        let binary =
            |op: &str, a, b| Expr::call(Op::Arithmetic(op.into()), vec![a, b], self.wide.clone());
        let square = binary("*", n.clone(), n.clone());
        let twice = binary("-", square, n);
        let sum = binary("/", twice, Expr::literal(self.wide.clone(), 2));
        let mut code = prologue(signature);
        code.extend(Expr::call(Op::Convert, vec![sum], self.ty.clone()).code);
        code
    }

    fn check(&self, p: &Program, m: &Method, candidate: &[Step]) -> Res<Vec<(&'static str, Bool)>> {
        let mut induction = vec![];
        let mut prove = |label: &'static str, holds: Bool| -> Res<()> {
            let violation = holds.not();
            discharge(label, &violation).map_err(|e| e.to_string())?;
            induction.push((label, violation));
            Ok(())
        };
        let word = |id: &str| Value::atom(self.ty.clone(), Int::new_const(id));
        let input = word("limit");
        let domain = math::range(&input).unwrap();
        let n = &input.raw;
        let ([answer], returns) = run(p, m, vec![input.clone()], candidate)?;
        let observe = [
            Step::Get(self.index),
            Step::Get(self.bound),
            Step::Get(self.total),
        ];
        let mut init = self.init.to_vec();
        init.extend_from_slice(&observe);
        let ([i0, end, s0], started) = run(p, m, vec![input.clone()], &init)?;
        let max = self.ty.bounds().1.parse::<Int>().unwrap();
        let invariant =
            |i: &Int, s: &Int| all(&[i.ge(0), i.le(n), s.ge(0), s.le(&max), (s * 2 + i).eq(i * i)]);
        prove(
            "base",
            domain.implies(all(&[started, end.eq(n), i0.eq(0), invariant(&i0, &s0)])),
        )?;

        let index = word("index");
        let total = word("total");
        let (i, s) = (&index.raw, &total.raw);
        let mut locals = vec![Value::void(); m.locals.len()];
        locals[0] = input.clone();
        locals[self.index as usize] = index.clone();
        locals[self.bound as usize] = input.clone();
        locals[self.total as usize] = total.clone();
        let ([condition], tested) = run(p, m, locals.clone(), self.test)?;
        let enter = condition.eq(1);
        let state = all(&[domain, invariant(i, s)]);
        prove("test", state.implies(all(&[tested, enter.eq(i.lt(n))])))?;

        let mut body = self.body.to_vec();
        body.push(Step::Drop);
        body.extend(observe);
        let ([next, limit, sum], advanced) = run(p, m, locals, &body)?;
        let active = all(&[state.clone(), enter.clone()]);
        prove(
            "checked_additions",
            active.implies(advanced.eq((s + i).le(&max))),
        )?;
        prove(
            "step",
            all(&[active.clone(), advanced.clone()]).implies(all(&[
                limit.eq(n),
                next.eq(i + 1),
                sum.eq(s + i),
                invariant(&next, &sum),
                (n - &next).lt(n - i),
            ])),
        )?;
        // A finite descending rank forces exit or a checked overflow.
        // The summary must agree in both directions, including failure.
        prove(
            "overflow",
            all(&[active, advanced.not()]).implies(returns.not()),
        )?;
        prove(
            "exit",
            all(&[state, enter.not()]).implies(all(&[returns, answer.eq(s)])),
        )?;
        Ok(induction)
    }
}

// The host meters Wasm instructions. For u32 the doubled sum fits a
// single unsigned Wasm lane even at MAX. Emit the same constant-time
// operation with and without verification. Recognition alone does not
// establish equivalence: both proof passes still check the saved loop.
pub(in crate::soroban) fn lower_sums(p: &mut Program) {
    for m in &mut p.methods {
        let sig = &p.defs.functions[&m.name];
        if sig.public
            && sig.ret == Ty::U32
            && m.iteration.is_none()
            && m.sum_source.is_none()
            && recognize(sig, m).is_some()
        {
            let mut code = prologue(sig);
            let n = Expr::one(Ty::U32, Step::Get(0));
            code.extend(Expr::call(Op::CheckedRangeSum, vec![n], Ty::U32).code);
            m.sum_source = Some(std::mem::replace(&mut m.code, code));
        }
    }
}

pub(super) fn summary(p: &Program, m: &Method) -> Res<Option<Unit<'static>>> {
    let signature = &p.defs.functions[&m.name];
    let Some(sum) = recognize(signature, m) else {
        if m.sum_source.is_some() {
            return Err("missing original checked range sum".into());
        }
        return Ok(None);
    };
    let code = if m.sum_source.is_some() {
        m.code.clone()
    } else {
        sum.candidate(signature)
    };
    let induction = sum.check(p, m, &code)?;
    Ok(Some(Unit {
        method: Cow::Owned(Method { code, ..m.clone() }),
        item: None,
        induction,
    }))
}

#[cfg(test)]
#[path = "../../../../tests/internal/summation.rs"]
mod tests;
