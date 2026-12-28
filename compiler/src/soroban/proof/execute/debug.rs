//! Induction for exact guest Vec/Map Debug loops, including formatters in
//! the arms of a derived SDK record. The theorem concerns the cursor and
//! the pure frame. Neither the rendered text nor successful allocation of
//! arbitrary-length text is assumed.
use super::*;
mod shape;

struct FormatLoop<'a> {
    step: &'a Step,
    init: &'a [Step],
    test: &'a Code,
    body: &'a Code,
    source: u32,
    bound: u32,
    cursor: u32,
    output: u32,
}

fn plans<'a>(p: &Program, m: &'a Method) -> Option<Vec<FormatLoop<'a>>> {
    fn collect<'a>(
        m: &Method,
        code: &'a [Step],
        arity: usize,
        out: &mut Vec<FormatLoop<'a>>,
    ) -> Option<()> {
        for (at, step) in code.iter().enumerate() {
            match step {
                Step::If(a, b) => {
                    collect(m, a, arity, out)?;
                    collect(m, b, arity, out)?;
                }
                Step::Block(block) => collect(m, block, arity, out)?,
                Step::While(..) => out.push(shape::recognize(m, code, at, arity)?),
                _ => {}
            }
        }
        Some(())
    }
    let mut out = vec![];
    collect(
        m,
        &m.code,
        p.defs.functions.get(&m.name)?.args.len(),
        &mut out,
    )?;
    Some(out)
}

impl FormatLoop<'_> {
    fn obligations(&self, p: &Program, m: &Method) -> Res<[Bool; 4]> {
        let mut x = Execution::new(p, m, None, None);
        let source = x.fresh(&m.locals[self.source as usize], "format_collection");
        let n = collections::len(&source);
        x.args.resize_with(m.locals.len(), Value::void);
        x.args[self.source as usize] = source.clone();
        let observe = [
            Step::Get(self.cursor),
            Step::Get(self.bound),
            Step::Get(self.output),
            Step::Get(self.source),
        ];
        let mut init = self.init.to_vec();
        init.extend_from_slice(&observe);
        let base = x.spec(&init, Phase::Body)?;
        let domain = all(&x.domain);
        let start = domain.implies(all(&[
            all(&x.guards),
            base[0].raw.eq(0),
            base[1].raw.eq(&n),
            collections::len(&base[2]).eq(4),
            base[3].eq(&source),
        ]));

        let i = Int::new_const("format_cursor");
        let index = Value::atom(Ty::U32, i.clone());
        let prior = x.fresh(&Ty::OwnedText, "format_prefix");
        x.args[self.cursor as usize] = index.clone();
        x.args[self.bound as usize] = base[1].clone();
        x.args[self.output as usize] = prior;
        let invariant = all(&[domain, i.ge(0), i.le(&n)]);
        let enter = x.spec(self.test, Phase::Body)?[0].test();
        let test = invariant.implies(all(&[
            all(&x.guards),
            enter.eq(i.lt(&n)),
            enter.not().implies(i.eq(&n)),
        ]));

        let mut body = self.body.clone();
        body.push(Step::Drop);
        body.extend(observe);
        body.push(Step::Get(self.output + 1));
        let map = matches!(source.ty, Ty::Map(..));
        if map {
            body.push(Step::Get(self.output + 2));
        }
        let after = x.spec(&body, Phase::Body)?;
        // A trapped iteration cannot justify the step vacuously.
        x.premises.extend([invariant.clone(), enter.clone()]);
        x.require_fold_witness().map_err(solve::explain)?;
        let completed = all(&[invariant, enter, all(&x.domain), all(&x.guards)]);
        let next = &after[0].raw;
        let progress = completed.implies(all(&[
            next.eq(&i + 1),
            next.le(&n),
            (&n - next).lt(&n - &i),
        ]));
        let positions = if map {
            let row = [source.clone(), index];
            let raw =
                |part: &str| function(&format!("raw_map_{part}_by_pos_{:?}", source.ty), &row);
            all(&[after[4].raw.eq(raw("key")), after[5].raw.eq(raw("val"))])
        } else {
            after[4].eq(&collections::at(&source, &index, &Ty::Val))
        };
        let frame = completed.implies(all(&[
            after[1].raw.eq(&n),
            after[3].eq(&source),
            positions,
            boolean(after[2].ty == Ty::OwnedText && x.effects.is_empty()),
        ]));
        Ok([start, test, progress, frame])
    }
}

// A method can have several independently generated formatters, such as
// two different SDK union variants. Group the negated statements by kind
// to avoid overwriting an earlier formatter's proof in the SMT archive.
pub(in crate::soroban::proof) fn induction(
    p: &Program,
    m: &Method,
) -> Res<Vec<(&'static str, Bool)>> {
    let Some(plans) = plans(p, m).filter(|plans| !plans.is_empty()) else {
        return Ok(vec![]);
    };
    // A short successful execution is required separately. This bound
    // never appears in the universal statement or the executable module.
    fn witness(code: &mut Code) {
        for step in code {
            match step {
                Step::If(a, b) => {
                    witness(a);
                    witness(b);
                }
                Step::Block(body) => witness(body),
                Step::While(a, b) => *step = Step::Bounded(std::mem::take(a), std::mem::take(b), 1),
                _ => {}
            }
        }
    }
    let mut one = m.clone();
    witness(&mut one.code);
    Execution::run(p, &one, None)?
        .require_fold_witness()
        .map_err(solve::explain)?;
    let mut claims = [vec![], vec![], vec![], vec![]];
    for plan in plans {
        for (group, claim) in claims.iter_mut().zip(plan.obligations(p, m)?) {
            group.push(claim);
        }
    }
    let mut obligations = vec![];
    let names = ["format_base", "format_guard", "format_step", "format_frame"];
    for (label, group) in names.into_iter().zip(claims) {
        let violation = all(&group).not();
        solve::require_induction(label, &violation).map_err(solve::explain)?;
        obligations.push((label, violation));
    }
    Ok(obligations)
}

pub(super) fn resume(x: &mut Execution<'_>, frame: &mut Frame, step: &Step) -> Res<Value> {
    let plan = plans(x.program, x.method)
        .filter(|_| {
            // Only original entry methods reach the induction hook.
            // Exclude transformed methods from other proof strategies.
            x.phase == Phase::Body
                && x.stack.len() == 1
                && x.item.is_none()
                && x.method.iteration.is_none()
                && x.program.methods.iter().any(|m| std::ptr::eq(m, x.method))
        })
        .and_then(|plans| plans.into_iter().find(|p| std::ptr::eq(p.step, step)))
        .ok_or("verification requires a finite loop bound")?;
    let bound = frame.locals[plan.bound as usize].clone();
    let cursor = plan.cursor as usize;
    let output = plan.output as usize;
    let seed = frame.locals[output].clone();
    let more = bound.raw.gt(1);
    let nonempty = bound.raw.gt(0);

    // Preserve the empty case and execute the real last body. A skipped
    // prefix might trap (for example, bytes_append can exceed u32::MAX).
    // Give it no fixed contents or guaranteed success.
    let completed = x.fresh(&Ty::Bool, "format_completed");
    x.guard(&all(&[frame.live.clone(), more.clone()]), completed.test());
    let mut last = Frame {
        locals: frame.locals.clone(),
        live: all(&[frame.live.clone(), nonempty.clone()]),
        returned: vec![],
        departures: vec![],
    };
    let prior = x.fresh(&Ty::OwnedText, "format_predecessor");
    last.locals[output] = Value::choose(&more, &prior, &seed);
    last.locals[cursor] = Value::atom(Ty::U32, nonempty.ite(&(&bound.raw - 1), &Int::from(0)));
    let first = x.domain.len();
    x.block(plan.body, &mut last)?;
    for fact in &mut x.domain[first..] {
        *fact = last.live.implies(&*fact);
    }
    frame.locals[output] = Value::branch(&nonempty, &last.locals[output], &seed);
    frame.locals[cursor] = bound;
    Ok(Value::void())
}

#[cfg(test)]
#[path = "../../../../tests/internal/debug_collection.rs"]
mod tests;
