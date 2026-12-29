//! Forward zip with a single lazy skip on the right. The right iterator
//! can pull twice on the first step and once thereafter. The proof must
//! establish that bound before any summary can use it. SDK responses
//! remain opaque on every path, including the optional final check.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::soroban::proof) struct Zip<'a> {
    at: usize,
    step: &'a Step,
    test: &'a Code,
    body: &'a Code,
    base: u32,
    input: u32,
    record: u32,
    field: &'a str,
}

// Slots reserved by the two snapshots, pull state, pair and item bindings.
// They must be contiguous, distinct and private to the generated traversal.
const ACC: u32 = 0;
const LEFT: u32 = 1;
const I: u32 = 2;
const N: u32 = 3;
const RIGHT: u32 = 4;
const J: u32 = 5;
const M: u32 = 6;
const SKIP: u32 = 7;
const SAVED: u32 = 8;
const A: u32 = 9;
const DONE: u32 = 10;
const READY: u32 = 11;
const B: u32 = 12;
const SIGNAL: u32 = 14;
const POINT: u32 = 15;
const NEXT: u32 = 16;

pub(in crate::soroban::proof) fn opaque(c: &Call) -> bool {
    matches!(&c.op, Op::Host(id) if matches!(id.as_str(),
        "bn254_g1_mul" | "bn254_g1_add" | "bn254_multi_pairing_check" |
        "bls12_381_g1_mul" | "bls12_381_g1_add" | "bls12_381_multi_pairing_check"))
}

fn call(op: Op, args: Vec<Ty>, ret: Ty) -> Step {
    Step::Call(Call { op, args, ret })
}
fn lit(ty: Ty, v: u32) -> Step {
    Expr::literal(ty, v).code.remove(0)
}
fn arithmetic(op: &str, ty: Ty) -> Step {
    call(Op::Arithmetic(op.into()), vec![Ty::U32, Ty::U32], ty)
}
fn compare(base: u32, i: u32, n: u32) -> Code {
    vec![
        Step::Get(base + i),
        Step::Get(base + n),
        arithmetic("<", Ty::Bool),
    ]
}

fn prelude(code: &[Step]) -> bool {
    code.iter().all(|s| match s {
        Step::Get(_) | Step::Drop | Step::Return => true,
        Step::If(a, b) => prelude(a) && prelude(b),
        Step::Call(c) => {
            matches!(
                c.op,
                Op::Field(_) | Op::Arithmetic(_) | Op::Failure | Op::Literal(_)
            ) || matches!(&c.op, Op::Host(id) | Op::ExplicitHost(id) if id == "vec_len")
        }
        _ => false,
    })
}

pub(in crate::soroban::proof) fn recognize<'a>(p: &Program, m: &'a Method) -> Option<Zip<'a>> {
    use Step::*;
    use Ty::*;
    let (at, step, test, body) = m.code.iter().enumerate().find_map(|(at, s)| match s {
        Block(inner) => match inner.as_slice() {
            [step @ While(test, body)] => Some((at, step, test, body)),
            _ => None,
        },
        _ => None,
    })?;
    let suffix = m.code[at + 1..].strip_prefix(&[Drop])?;
    let sig = p.defs.functions.get(&m.name)?;
    let prefix = m.code[..at].strip_prefix(&prologue(sig)[..])?;
    // Six seed instructions, seven for the left snapshot, eight for the
    // projected right snapshot and four initializing skip and done.
    let start = prefix.len().checked_sub(6 + 7 + 8 + 4)?;
    let (before, init) = prefix.split_at(start);
    let [Get(record), Step::Call(projection), _, _, _, Set(base), Get(input), ..] = init else {
        return None;
    };
    let Op::Field(field) = &projection.op else {
        return None;
    };
    let b = *base;
    let (_, left @ Vec(fr)) = sig.args.get(*input as usize)? else {
        return None;
    };
    let (point, service) = match **fr {
        Curve(Wrapper::Bn254Fr) => (Curve(Wrapper::Bn254G1Affine), "bn254"),
        Curve(Wrapper::Bls12381Fr) => (Curve(Wrapper::Bls12381G1Affine), "bls12_381"),
        _ => return None,
    };
    let right = Vec(Box::new(point.clone()));
    let scalar = fr.as_ref().clone();
    let pair = Tuple(vec![scalar.clone(), point.clone()]);
    let layout = [
        point.clone(),
        left.clone(),
        U32,
        U32,
        right.clone(),
        U32,
        U32,
        U32,
        point.clone(),
        scalar.clone(),
        Bool,
        Bool,
        point.clone(),
        pair,
        scalar.clone(),
        point.clone(),
        point.clone(),
    ];
    // Pair elimination appends two private temporaries after allocating
    // all user locals, including those in the continuation.
    let first = u32::try_from(m.locals.len()).ok()?.checked_sub(2)?;
    let second = first + 1;
    if b as usize != sig.args.len()
        || m.locals.get(b as usize..b as usize + layout.len()) != Some(&layout)
        || first <= b + NEXT
        || m.locals[first as usize] != scalar
        || m.locals[second as usize] != point
        || projection.args != [sig.args.get(*record as usize)?.1.clone()]
        || projection.ret != right
        || !prelude(before)
        || !fold::separate(suffix, &(b + LEFT..=b + NEXT), *input)
        || !fold::separate(suffix, &(first..=second), *input)
        || *test != compare(b, I, N)
    {
        return None;
    }
    let get = |i| Get(b + i);
    let set = |i| Set(b + i);
    let host = |id: &str, args, ret| call(Op::Host(id.into()), args, ret);
    let len = |ty: &Ty| host("vec_len", vec![ty.clone()], U32);
    let optional = Option(Box::new(point.clone()));
    let field_read = Step::Call(projection.clone());
    let zero = || lit(U32, 0);
    let one = || lit(U32, 1);
    let flag = |v: bool| lit(Bool, u32::from(v));
    if init
        != [
            Get(*record),
            field_read.clone(),
            zero(),
            call(
                Op::Optional(Optional::Lookup("vec_get".into(), point.clone())),
                vec![right.clone(), U32],
                optional.clone(),
            ),
            call(Op::Unwrap, vec![optional], point.clone()),
            set(ACC),
            Get(*input),
            set(LEFT),
            zero(),
            set(I),
            get(LEFT),
            len(left),
            set(N),
            Get(*record),
            field_read,
            set(RIGHT),
            zero(),
            set(J),
            get(RIGHT),
            len(&right),
            set(M),
            one(),
            set(SKIP),
            flag(false),
            set(DONE),
        ]
    {
        return None;
    }
    let void = || lit(Void, 0);
    let consume = vec![
        get(RIGHT),
        get(J),
        host("vec_get", vec![right, U32], point.clone()),
        set(SAVED),
        get(SKIP),
        zero(),
        arithmetic("==", Bool),
        If(
            vec![void()],
            vec![
                get(SKIP),
                one(),
                arithmetic("-", U32),
                set(SKIP),
                void(),
                Leave(0),
            ],
        ),
        Drop,
        get(SAVED),
        set(B),
        flag(true),
        set(READY),
        void(),
    ];
    let right_step = vec![
        Block(consume),
        Drop,
        get(J),
        one(),
        arithmetic("+", U32),
        set(J),
        get(READY),
        If(vec![flag(false), set(DONE), void(), Leave(0)], vec![void()]),
    ];
    let pull = While(compare(b, J, M), right_step);
    let iter = vec![
        get(LEFT),
        get(I),
        host("vec_get", vec![left.clone(), U32], scalar.clone()),
        set(A),
        flag(false),
        set(READY),
        get(DONE),
        If(vec![void()], vec![flag(true), set(DONE), Block(vec![pull])]),
        Drop,
        get(READY),
        If(vec![void()], vec![void(), Leave(1)]),
        Drop,
        get(A),
        get(B),
        Set(second),
        Set(first),
        Get(first),
        set(SIGNAL),
        Get(second),
        set(POINT),
        get(POINT),
        get(SIGNAL),
        host(
            &format!("{service}_g1_mul"),
            vec![point.clone(), scalar],
            point.clone(),
        ),
        set(NEXT),
        get(ACC),
        get(NEXT),
        host(
            &format!("{service}_g1_add"),
            vec![point.clone(), point.clone()],
            point,
        ),
        set(ACC),
        void(),
        Drop,
        void(),
    ];
    if body[..]
        != [
            Block(iter),
            Drop,
            get(I),
            one(),
            arithmetic("+", U32),
            set(I),
            void(),
        ]
    {
        return None;
    }
    Some(Zip {
        at,
        step,
        test,
        body,
        base: b,
        input: *input,
        record: *record,
        field,
    })
}

// The exact matched body contains only one nested loop. The two-pass
// expansion retains the original final guard, checked independently below.
fn limited(steps: &[Step]) -> Code {
    steps
        .iter()
        .map(|s| match s {
            Step::While(test, body) => Step::Bounded(test.clone(), body.clone(), 2),
            Step::Block(body) => Step::Block(limited(body)),
            Step::If(a, b) => Step::If(limited(a), limited(b)),
            s => s.clone(),
        })
        .collect()
}

impl Zip<'_> {
    fn slot(&self, k: u32) -> usize {
        (self.base + k) as usize
    }

    fn position(&self, frame: &mut Frame, i: &Int) {
        let first = i.eq(0);
        let j = first.ite(&Int::from(0), &(i + 1));
        let skip = first.ite(&Int::from(1), &Int::from(0));
        frame.locals[self.slot(I)] = Value::atom(Ty::U32, i.clone());
        frame.locals[self.slot(J)] = Value::atom(Ty::U32, j);
        frame.locals[self.slot(SKIP)] = Value::atom(Ty::U32, skip);
    }

    // For a Boolean status, capture the actual final SDK reply on the
    // stack. The proof-only local is beyond every source local. Neither
    // the call nor any subsequent operation is replaced. The initial
    // locals are arbitrary, so the proof is independent of the fold value.
    fn reply(&self, p: &Program, m: &Method) -> Res<Option<Bool>> {
        let ret = &p.defs.functions[&m.name].ret;
        if !matches!(ret, Ty::Result(ok, _) if **ok == Ty::Bool) {
            return Ok(None);
        }
        let invalid = "zip_reply requires one straight-line SDK status and an Ok return";
        let suffix = &m.code[self.at + 2..];
        let mut observed = None;
        for (n, s) in suffix.iter().enumerate() {
            match s {
                Step::Get(_) | Step::Set(_) | Step::Drop => {}
                Step::Call(c) if c.ret == Ty::Bool && opaque(c) && observed.is_none() => {
                    observed = Some(n + 1);
                }
                Step::Call(c)
                    if matches!(
                        c.op,
                        Op::Pack(_)
                            | Op::Field(_)
                            | Op::SdkNeg(_)
                            | Op::Literal(_)
                            | Op::Arithmetic(_)
                            | Op::Wrap
                    ) => {}
                _ => return Err(invalid.into()),
            }
        }
        let at = observed.ok_or(invalid)?;
        let saved = m.locals.len() as u32;
        let mut probe = suffix[..at].to_vec();
        probe.extend([Step::Set(saved), Step::Get(saved)]);
        probe.extend_from_slice(&suffix[at..]);
        probe.push(Step::Get(saved));
        let mut x = Execution::new(p, m, None, None);
        for (i, ty) in m.locals.iter().enumerate() {
            let value = x.input(ty, Int::new_const(format!("zip_local_{i}")));
            x.args.push(value);
        }
        let result = x.spec(&probe, Phase::Body)?;
        let [output, status] = &result[..] else {
            return Err(invalid.into());
        };
        let Term::Wrapped(payload) = &*output.term else {
            return Err(invalid.into());
        };
        // Both answers must still be available independently of the
        // universal counterexample query and any user precondition.
        for answer in [0, 1] {
            x.premises = vec![status.raw.eq(answer)];
            x.require_fold_witness().map_err(solve::explain)?;
        }
        let success = all(&[all(&x.domain), all(&x.guards)]);
        Ok(Some(success.implies(all(&[
            boolean(&output.ty == ret && payload.ty == Ty::Bool),
            output.present(),
            payload.eq(status),
        ]))))
    }

    pub(super) fn induction(&self, p: &Program, m: &Method) -> Res<Vec<(&'static str, Bool)>> {
        let mut obligations = vec![];
        let mut prove = |label: &'static str, holds: Bool| -> Res<()> {
            let violation = holds.not();
            solve::require_induction(label, &violation).map_err(solve::explain)?;
            obligations.push((label, violation));
            Ok(())
        };
        let mut x = Execution::new(p, m, None, None);
        let mut locals = vec![Value::void(); m.locals.len()];
        for (k, (_, ty)) in p.defs.functions[&m.name].args.iter().enumerate() {
            locals[k] = x.input(ty, Int::new_const(format!("zip_arg_{k}")));
        }
        let input = locals[self.input as usize].clone();
        let projected = execute::field(&locals[self.record as usize], self.field);
        let mut frame = Frame {
            locals,
            live: boolean(true),
            departures: vec![],
            returned: vec![],
        };
        let mut start = m.code[..self.at].to_vec();
        start.extend(Expr::void().code);
        x.block(&start, &mut frame)?;
        let get = |k| frame.locals[self.slot(k)].clone();
        let left = get(LEFT);
        let right = get(RIGHT);
        let n = get(N).raw;
        let limit = get(M).raw;
        let entry = all(&[all(&x.domain), all(&x.guards)]);
        let initial = all(&[entry.clone(), frame.live.clone()]);
        // A successful early return could bypass the final SDK status.
        // Check its wire failure condition independently of the loop path.
        let early = frame
            .returned
            .iter()
            .map(|(when, value)| when.implies(x.has_wire_tag(value, &Ty::Error)))
            .collect::<Vec<_>>();
        let (_, first) = vector_read(&right, &Value::constant(Ty::U32, "0"), &get(ACC).ty);
        prove(
            "zip_base",
            all(&[
                entry.implies(all(&early)),
                initial.implies(all(&[
                    left.eq(&input),
                    right.raw.eq(projected),
                    n.eq(collections::len(&left)),
                    limit.eq(collections::len(&right)),
                    n.ge(0),
                    limit.le(u32::MAX as i64),
                    limit.eq(&n + 1),
                    get(I).raw.eq(0),
                    get(J).raw.eq(0),
                    get(SKIP).raw.eq(1),
                    get(DONE).raw.eq(0),
                    get(ACC).eq(&first),
                ])),
            ]),
        )?;

        // Check the final guard of the inner unrolling and all control
        // paths independently of any service completion or user premise.
        let i = Int::new_const("zip_index");
        frame.live = boolean(true);
        self.position(&mut frame, &i);
        let state = all(&[initial, i.ge(0), i.le(&n)]);
        let test = x.block(self.test, &mut frame)?.test();
        prove("zip_test", state.implies(test.eq(i.lt(&n))))?;
        prove(
            "zip_exit",
            all(&[state.clone(), test.not()]).implies(i.eq(&n)),
        )?;
        let active = all(&[state, test]);
        x.premises.push(active.clone());
        x.require_fold_witness().map_err(solve::explain)?;
        let mut controls = limited(self.body);
        let Step::Block(items) = &mut controls[0] else {
            return Err("missing zip item block".into());
        };
        // The matched trailing two calls use the selected POINT and
        // SIGNAL, assign ACC, and have no access to the cursor slots.
        let user_body = items.len().checked_sub(11).ok_or("missing SDK updates")?;
        items.truncate(user_body);
        items.extend(Expr::void().code);
        x.block(&controls, &mut frame)?;
        let get = |k| &frame.locals[self.slot(k)];
        let (left_valid, a) = vector_read(&left, &Value::atom(Ty::U32, i.clone()), &get(SIGNAL).ty);
        let (right_valid, b) = vector_read(&right, &Value::atom(Ty::U32, &i + 1), &get(POINT).ty);
        prove(
            "zip_pull",
            active.implies(all(&[
                frame.live.clone(),
                all(&x.guards).eq(all(&[left_valid, right_valid])),
                get(READY).test(),
                get(DONE).raw.eq(0),
                get(SKIP).raw.eq(0),
            ])),
        )?;
        let next = &get(I).raw;
        prove(
            "zip_step",
            active.implies(all(&[
                next.eq(&i + 1),
                next.le(&n),
                (&n - next).lt(&n - &i),
                get(J).raw.eq(next + 1),
                get(J).raw.le(&limit),
                get(N).raw.eq(&n),
                get(M).raw.eq(&limit),
                get(LEFT).eq(&left),
                get(RIGHT).eq(&right),
            ])),
        )?;
        prove(
            "zip_items",
            active.implies(all(&[get(SIGNAL).eq(&a), get(POINT).eq(&b)])),
        )?;
        if let Some(status) = self.reply(p, m)? {
            prove("zip_reply", status)?;
        }

        let mut witness = m.clone();
        witness.code[self.at] = Step::Block(vec![Step::Bounded(
            self.test.clone(),
            limited(self.body),
            1,
        )]);
        Execution::run(p, &witness, None)?
            .require_fold_witness()
            .map_err(solve::explain)?;
        Ok(obligations)
    }

    pub(in crate::soroban::proof) fn resume(
        &self,
        x: &mut Execution<'_>,
        frame: &mut Frame,
        step: &Step,
    ) -> Res<Value> {
        if x.phase != Phase::Body || x.stack.len() != 1 || !std::ptr::eq(self.step, step) {
            return Err("expected the proved zipped traversal".into());
        }
        let n = frame.locals[self.slot(N)].raw.clone();
        let total = self.slot(ACC);
        let seed = frame.locals[total].clone();
        let nonempty = n.gt(0);
        let completed = x.fresh(&Ty::Bool, "zip_completed");
        x.guard(&all(&[frame.live.clone(), n.gt(1)]), completed.test());
        let active = all(&[frame.live.clone(), nonempty.clone()]);
        let mut last = Frame {
            locals: frame.locals.clone(),
            live: active.clone(),
            returned: vec![],
            departures: vec![],
        };
        self.position(&mut last, &nonempty.ite(&(&n - 1), &Int::from(0)));
        let prior = x.fresh(&seed.ty, "zip_predecessor");
        last.locals[total] = Value::choose(&n.le(1), &seed, &prior);
        let first = x.domain.len();
        x.block(&limited(self.body), &mut last)?;
        x.guard(&active, last.live);
        for fact in &mut x.domain[first..] {
            *fact = active.implies(&*fact)
        }
        frame.locals[total] = Value::branch(&nonempty, &last.locals[total], &seed);
        Ok(Value::void())
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/zip.rs"]
mod tests;
