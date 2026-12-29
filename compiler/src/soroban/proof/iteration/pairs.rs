//! Two nested scans with a shared candidate vector. Each successful SDK
//! try-call consumes exactly the current position and starts a fresh scan
//! for the next request. A failure leaves the vector available to later
//! comparisons. The only carried state is the remaining vector.
use super::vector::*;
use super::*;

const CONTROL: &str = "consume_on_success needs a forward iterator, a fresh scan of the remaining vector and a break after deleting the successful index";
const EFFECT: &str = "a batch step must make one guarded fallible call and consume no other state";

fn operation(op: Op, args: Vec<Expr>, ret: Ty) -> Code {
    Expr::call(op, args, ret).code
}

fn cursor(i: u32) -> Expr {
    slot(i, Ty::U32)
}

fn advance(i: u32) -> Code {
    let mut end = vec![Step::Drop];
    end.extend(operation(
        Op::Arithmetic("+".into()),
        vec![cursor(i), Expr::literal(Ty::U32, 1)],
        Ty::U32,
    ));
    end.push(Step::Set(i));
    end.extend(Expr::void().code);
    end
}

fn check(code: &Code) -> Code {
    let mut assertion = operation(
        Op::Assert,
        vec![Expr {
            ty: Ty::Bool,
            code: code.clone(),
        }],
        Ty::Void,
    );
    assertion.push(Step::Drop);
    assertion
}

struct Scan {
    queue: u32,
    outer: u32,
    inner: u32,
    start: Code,
    outer_test: Code,
    load: Code,
    inner_test: Code,
    body: Code,
    finish: Code,
}

// Only the two current records, the client and immutable inputs can
// supply values. No scratch slot from a previous candidate may be read.
// The only vector edit is checked below on every possible exit path.
fn isolated(
    code: &[Step],
    queue: u32,
    original: u32,
    scratch: &std::ops::Range<usize>,
    assigned: &mut BTreeSet<u32>,
) -> bool {
    code.iter().all(|s| match s {
        Step::Get(k) => (*k < queue && *k != original) || assigned.contains(k),
        Step::Set(k) if *k == queue || scratch.contains(&(*k as usize)) => {
            assigned.insert(*k);
            true
        }
        Step::Drop | Step::Leave(1) => true,
        Step::If(yes, no) => {
            let mut other = assigned.clone();
            let ok = isolated(yes, queue, original, scratch, assigned)
                && isolated(no, queue, original, scratch, &mut other);
            assigned.retain(|k| other.contains(k));
            ok
        }
        Step::Call(c) => match &c.op {
            Op::Arithmetic(id) => matches!(id.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">="),
            Op::Host(id) | Op::ExplicitHost(id) => matches!(id.as_str(), "vec_len" | "vec_del"),
            Op::External(Invocation {
                fallible: true,
                method: Some(_),
                output,
            }) => *output == Ty::Result(Box::new(Ty::Val), Box::new(Ty::Error)) && c.ret == *output,
            Op::Literal(_)
            | Op::Field(_)
            | Op::IsSome
            | Op::Unwrap
            | Op::UnwrapError
            | Op::Pack(_)
            | Op::Accepts(_) => true,
            _ => false,
        },
        _ => false,
    })
}

impl Scan {
    fn parse(sig: &Signature, m: &Method, left: u32, right: u32) -> Res<Self> {
        let vector = |i: u32| match sig.args.get(i as usize) {
            Some((_, Ty::Vec(t))) => Ok(t.as_ref()),
            _ => Err(CONTROL),
        };
        let (a, b) = (vector(left)?, vector(right)?);
        let queue = sig.args.len() as u32;
        let saved = queue + 2;
        let outer = saved + 1;
        let inner = outer + 3;
        let remaining = Ty::Vec(Box::new(b.clone()));
        let tail = m.code.strip_prefix(&prologue(sig)[..]).ok_or(CONTROL)?;
        let [Step::Get(src), Step::Set(pool), Step::Get(target), Step::Set(peer), rest @ ..] = tail
        else {
            return Err(CONTROL.into());
        };
        if left == right
            || *src != right
            || *pool != queue
            || *peer != queue + 1
            || sig.args.get(*target as usize).map(|(_, t)| t) != Some(&Ty::Address)
            || m.locals.get(queue as usize..=inner as usize + 2)
                != Some(
                    &[
                        remaining.clone(),
                        Ty::Address,
                        Ty::Vec(Box::new(a.clone())),
                        Ty::U32,
                        Ty::U32,
                        a.clone(),
                        Ty::U32,
                        Ty::U32,
                        b.clone(),
                    ][..],
                )
        {
            return Err(CONTROL.into());
        }
        let mut loop_code = rest.to_vec();
        loop_code.push(Step::Drop);
        let pass = Pass::parse(&loop_code, left, saved, a).map_err(|_| CONTROL)?;
        let [init @ .., Step::Block(scan)] = pass.work else {
            return Err(CONTROL.into());
        };
        let [Step::While(test, body)] = &scan[..] else {
            return Err(CONTROL.into());
        };
        let mut head = Expr::literal(Ty::U32, 0).code;
        head.push(Step::Set(inner));
        head.extend(length(queue, b).code);
        head.push(Step::Set(inner + 1));
        let lt = operation(
            Op::Arithmetic("<".into()),
            vec![cursor(inner), cursor(inner + 1)],
            Ty::Bool,
        );
        let [Step::Block(item), suffix @ ..] = &body[..] else {
            return Err(CONTROL.into());
        };
        if init != head || *test != lt || suffix != advance(inner) {
            return Err(CONTROL.into());
        }
        let get = Expr::call(
            Op::Optional(Optional::Lookup("vec_get".into(), b.clone())),
            vec![slot(queue, remaining), cursor(inner)],
            Ty::Option(Box::new(b.clone())),
        );
        let mut read = operation(Op::Unwrap, vec![get], b.clone());
        read.push(Step::Set(inner + 2));
        let work = item.strip_prefix(&read[..]).ok_or(CONTROL)?;
        let mut assigned = BTreeSet::from([queue, queue + 1, outer + 2, inner, inner + 2]);
        let scratch = (inner as usize + 3)..m.locals.len();
        if !isolated(work, queue, right, &scratch, &mut assigned) {
            return Err(EFFECT.into());
        }
        let start = tail[..tail.len() - 1].to_vec();
        // The outer Pass has authenticated its exact lookup and update.
        let finish = advance(outer);
        let mut load = operation(
            Op::Host("vec_get".into()),
            vec![slot(saved, Ty::Vec(Box::new(a.clone()))), cursor(outer)],
            a.clone(),
        );
        load.push(Step::Set(outer + 2));
        load.extend(init.iter().cloned());
        Ok(Self {
            queue,
            outer,
            inner,
            start,
            outer_test: pass.test.clone(),
            load,
            inner_test: test.clone(),
            body: body.clone(),
            finish,
        })
    }

    fn entry(&self, sig: &Signature) -> Code {
        let mut code = prologue(sig);
        code.extend(self.start.clone());
        code.extend(Expr::void().code);
        code
    }

    fn step(&self, sig: &Signature) -> Code {
        // Save ghost indices before the ordinary scratch slots are reused.
        // Assert each actual loop test after restoring its own length.
        let mut code = prologue(sig);
        // Only skip the zero initializers authenticated in parse().
        // Lengths and current records are reloaded from the candidate inputs.
        let resume = |code: &mut Code, steps: &[Step], cursor: u32| {
            let pos = steps.iter().position(|s| *s == Step::Set(cursor)).unwrap();
            code.extend_from_slice(&steps[..pos - 1]);
            code.extend_from_slice(&steps[pos + 1..]);
        };
        code.extend([
            Step::Get(self.queue),
            Step::Set(self.outer),
            Step::Get(self.queue + 1),
            Step::Set(self.inner),
        ]);
        resume(&mut code, &self.start, self.outer);
        code.extend(check(&self.outer_test));
        resume(&mut code, &self.load, self.inner);
        code.extend(check(&self.inner_test));
        // This block represents one inner pass, including the exact leave
        // target of the break. The induction check accounts for both exits.
        code.push(Step::Block(self.body.clone()));
        code
    }
}

pub(super) fn units<'a>(
    p: &Program,
    m: &Method,
    plan: &'a Iteration,
    remaining: u32,
) -> Res<[Unit<'a>; 2]> {
    let sig = &p.defs.functions[&m.name];
    let scan = Scan::parse(sig, m, plan.collection, remaining)?;
    let mut entry = m.clone();
    entry.iteration = None;
    entry.code = scan.entry(sig);
    let mut pair = m.clone();
    pair.rules = plan.rules.clone();
    pair.code = scan.step(sig);
    let induction = scan.induction(p, m, plan.collection, remaining)?;
    Ok([
        Unit {
            method: Cow::Owned(entry),
            item: None,
            induction,
        },
        Unit {
            method: Cow::Owned(pair),
            item: Some(&plan.index),
            induction: vec![],
        },
    ])
}

// Replay the actual control instructions. Numeric induction is over
// arbitrary lengths and cursors. A candidate vector can be any remaining
// subsequence, even when equal-looking entries occur more than once.
impl Scan {
    fn induction(
        &self,
        p: &Program,
        m: &Method,
        left: u32,
        right: u32,
    ) -> Res<Vec<(&'static str, Bool)>> {
        let mut obligations = vec![];
        let mut prove = |label: &'static str, holds: Bool| -> Res<()> {
            let violation = holds.not();
            solve::require_induction(label, &violation).map_err(solve::explain)?;
            obligations.push((label, violation));
            Ok(())
        };
        let mut x = Execution::new(p, m, None, None);
        let sig = &p.defs.functions[&m.name];
        let mut locals = sig
            .args
            .iter()
            .map(|(name, t)| x.input(t, Int::new_const(format!("arg_{name}"))))
            .collect::<Vec<_>>();
        let requests = locals[left as usize].clone();
        let choices = locals[right as usize].clone();
        locals.resize_with(m.locals.len(), Value::void);
        let mut f = Frame {
            locals,
            live: boolean(true),
            returned: vec![],
            departures: vec![],
        };
        let n = collections::len(&requests);
        let k = collections::len(&choices);
        let max = i64::from(u32::MAX);
        let (a, b, q) = (
            self.outer as usize,
            self.inner as usize,
            self.queue as usize,
        );
        let run = |x: &mut Execution<'_>, f: &mut Frame, code: &Code| -> Res<()> {
            let mut work = code.clone();
            work.extend(Expr::void().code);
            x.block(&work, f)?;
            Ok(())
        };
        run(&mut x, &mut f, &self.start)?;
        prove(
            "base",
            all(&x.domain).implies(all(&[
                all(&x.guards),
                f.locals[a].raw.eq(0),
                f.locals[a + 1].raw.eq(&n),
                f.locals[a - 1].eq(&requests),
                f.locals[q].eq(&choices),
            ])),
        )?;
        let i = Int::new_const("request_position");
        let j = Int::new_const("candidate_position");
        f.locals[a] = Value::atom(Ty::U32, i.clone());
        let outer = x.block(&self.outer_test, &mut f)?.test();
        let invariant = all(&[
            all(&x.domain),
            i.ge(0),
            i.le(&n),
            n.le(max),
            k.ge(0),
            k.le(max),
        ]);
        prove(
            "outer",
            invariant.implies(all(&[outer.eq(i.lt(&n)), outer.not().implies(i.eq(&n))])),
        )?;
        run(&mut x, &mut f, &self.load)?;
        let active = all(&[invariant, outer, all(&x.domain)]);
        let (decoded, selected) = vector_read(
            &requests,
            &Value::atom(Ty::U32, i.clone()),
            &m.locals[a + 2],
        );
        prove(
            "restart",
            active.implies(all(&[
                all(&x.guards).eq(&decoded),
                f.locals[b].raw.eq(0),
                f.locals[b + 1].raw.eq(&k),
                f.locals[a + 2].eq(&selected),
            ])),
        )?;
        f.locals[b] = Value::atom(Ty::U32, j.clone());
        let enter = x.block(&self.inner_test, &mut f)?.test();
        let scan = all(&[active, j.ge(0), j.le(&k)]);
        prove(
            "test",
            scan.implies(all(&[enter.eq(j.lt(&k)), enter.not().implies(j.eq(&k))])),
        )?;

        // On exhaustion or on break, the outer loop executes exactly
        // this suffix. It advances even if the candidate vector was empty.
        let mut finish = Expr::void().code;
        finish.extend(self.finish.clone());
        x.block(&finish, &mut f)?;
        let next = &f.locals[a].raw;
        prove(
            "progress",
            scan.implies(all(&[
                all(&x.guards).eq(&decoded),
                next.eq(&i + 1),
                next.le(&n),
                (&n - next).lt(&n - &i),
            ])),
        )?;
        f.locals[a] = Value::atom(Ty::U32, i);
        x.block(&self.body, &mut f)?;
        // A fallible invocation must precede the only collection edit.
        // There is exactly one lexical exit from the candidate scan.
        let (stop, call, deletion, response) = match (
            f.departures.as_slice(),
            x.effects.as_slice(),
            x.responses.as_slice(),
            f.returned.as_slice(),
        ) {
            ([stop], [call, deletion], [reply], [])
                if stop.level == 0
                    && matches!(call.op, Op::External(_))
                    && matches!(&deletion.op, Op::Host(id) if id == "vec_del")
                    && deletion.args.len() == 2 =>
            {
                (stop, call, deletion, reply)
            }
            _ => return Err(EFFECT.into()),
        };
        let (pool, index) = (&deletion.args[0], &deletion.args[1]);

        let step = all(&[scan, enter, all(&x.domain)]);
        let (candidate, item) =
            vector_read(&choices, &Value::atom(Ty::U32, j.clone()), &m.locals[b + 2]);
        let well_typed = all(&[decoded, candidate]);
        prove(
            "guards",
            step.implies(all(&[
                all(&x.guards).eq(&well_typed),
                f.locals[b + 2].eq(&item),
            ])),
        )?;
        let step = all(&[step, well_typed]);
        let accepted = response.present();
        let consumed = all(&[call.active.clone(), accepted.clone()]);
        // Exclude a dead invocation or a permanently unreachable branch.
        // These existential checks never enter the universal claims.
        for outcome in [&accepted, &accepted.not()] {
            let reach = all(&[step.clone(), call.active.clone(), outcome.clone()]);
            let solver = solve::solver(&[], &reach).map_err(solve::explain)?;
            if !x
                .lookups
                .reachable(&solver, "batch call")
                .map_err(solve::explain)?
            {
                return Err("no reachable pair with both possible call statuses".into());
            }
        }
        prove(
            "selection",
            step.implies(all(&[
                stop.when.eq(&consumed),
                f.live.eq(consumed.not()),
                deletion.active.eq(&consumed),
                consumed.implies(all(&[pool.eq(&choices), index.raw.eq(&j)])),
            ])),
        )?;
        let later = &f.locals[b].raw;
        prove(
            "continue",
            all(&[step.clone(), f.live.clone()]).implies(all(&[
                later.eq(&j + 1),
                later.le(&k),
                (&k - later).lt(&k - &j),
                f.locals[q].eq(&choices),
                f.locals[b + 1].raw.eq(&k),
            ])),
        )?;

        let rest = &stop.locals[q];
        let selected = all(&[step, stop.when.clone()]);
        let after = collections::len(rest);
        prove(
            "consume",
            selected.implies(all(&[after.eq(&k - 1), after.ge(0), after.lt(&k)])),
        )?;
        // A symbolic observation proves preservation of every other
        // position in order, including when values repeat.
        let pos = Int::new_const("retained_position");
        let before = pos.lt(&j).ite(&pos, &(&pos + 1));
        let read =
            |v: &Value, key: Int| collections::at(v, &Value::atom(Ty::U32, key), &m.locals[b + 2]);
        prove(
            "order",
            all(&[selected, pos.ge(0), pos.lt(&after)]).implies(all(&[
                before.ge(0),
                before.lt(&k),
                before.ne(&j),
                read(rest, pos).eq(&read(&choices, before)),
            ])),
        )?;
        Ok(obligations)
    }
}
