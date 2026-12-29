//! Scalar replacement for straight-line, non-escaping Rust records.
//! The source model sees the original declarations. The verifier executes
//! the rewritten code lifted from Wasm against the same caller obligations.
use super::*;

fn record(defs: &Defs, ty: &Ty) -> bool {
    match ty {
        Ty::GenericRecord(_) | Ty::LocalRecord(_) => true,
        Ty::Named(id) => defs.names.local_records.contains(id),
        _ => false,
    }
}

fn scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Bool | Ty::U8 | Ty::I8 | Ty::U16 | Ty::I16 | Ty::U32 | Ty::I32
    )
}

// Only small, private record constructors and accessor bodies. No code
// movement across calls, exits, loops, user specifications or SDK state.
fn leaf(defs: &Defs, method: &Method) -> bool {
    let sig = &defs.functions[&method.name];
    !sig.public
        && method.rules.is_empty()
        && method.iteration.is_none()
        && method.sum_source.is_none()
        && method.code.len() <= 24
        && method.locals.len() <= 8
        && (record(defs, &sig.ret) || sig.args.iter().any(|(_, ty)| record(defs, ty)))
        && method.code.iter().all(|step| match step {
            Step::Get(_) | Step::Set(_) | Step::Drop => true,
            Step::Call(call) => match &call.op {
                Op::Pack(_)
                | Op::Field(_)
                | Op::Literal(_)
                | Op::Assert
                | Op::Convert
                | Op::IntCast
                | Op::Arithmetic(_)
                | Op::Representation => true,
                Op::Host(name) => name == "vec_get",
                _ => false,
            },
            _ => false,
        })
}

struct Expanded {
    locals: Vec<Ty>,
    code: Code,
    inlined: BTreeSet<String>,
}

// Save arguments before executing the body. Contiguous loads from existing
// locals can be paired directly with fresh destinations. Otherwise leave
// every computation in position and consume the stack in reverse order.
fn bind(code: &mut Code, base: u32, n: usize) {
    let start = code.len().saturating_sub(n);
    if code.len() >= n && code[start..].iter().all(|s| matches!(s, Step::Get(_))) {
        let gets = code.split_off(start);
        for (i, get) in gets.into_iter().enumerate() {
            code.extend([get, Step::Set(base + i as u32)]);
        }
    } else {
        code.extend((0..n as u32).rev().map(|i| Step::Set(base + i)));
    }
}

fn expand(defs: &Defs, leaves: &BTreeMap<String, Method>, m: &Method) -> Option<Expanded> {
    let mut locals = m.locals.clone();
    let mut code = Vec::new();
    let mut inlined = BTreeSet::new();
    let mut candidate = false;
    for step in &m.code {
        match step {
            Step::Invoke(id) if leaves.contains_key(id) => {
                let callee = &leaves[id];
                let base = locals.len() as u32;
                locals.extend_from_slice(&callee.locals);
                bind(&mut code, base, defs.functions[id].args.len());
                code.extend(callee.code.iter().map(|s| match s {
                    Step::Get(x) => Step::Get(base + x),
                    Step::Set(x) => Step::Set(base + x),
                    s => s.clone(),
                }));
                inlined.insert(id.clone());
                candidate = true;
            }
            Step::Get(_) | Step::Set(_) | Step::Drop | Step::Invoke(_) => code.push(step.clone()),
            Step::Call(c) => {
                candidate |= matches!(c.op, Op::Pack(_)) && record(defs, &c.ret);
                code.push(step.clone());
            }
            _ => return None,
        }
    }
    candidate.then_some(Expanded {
        locals,
        code,
        inlined,
    })
}

#[derive(Clone)]
struct Snapshot {
    base: u32,
    names: Vec<String>,
    width: usize,
}

impl Snapshot {
    fn field(&self, key: &str) -> Option<u32> {
        let index = if self.names.is_empty() {
            key.parse::<usize>().ok()?
        } else {
            self.names.iter().position(|k| k == key)?
        };
        (index < self.width).then(|| self.base + index as u32)
    }
}

fn eligible(defs: &Defs, call: &Call) -> bool {
    (record(defs, &call.ret) || matches!(call.ret, Ty::Tuple(_)))
        && !call.args.is_empty()
        && call.args.len() <= 16
        && call
            .args
            .iter()
            .all(|t| scalar(t) || matches!(t, Ty::Array(item, _) if scalar(item)))
}

// Each destination refers to an immutable snapshot, including after a
// copy or a later reassignment of the original. If a projected value or
// local has another representation, abandon the whole candidate.
fn replace(defs: &Defs, expanded: &mut Expanded) -> Option<()> {
    let mut saved = BTreeMap::<u32, Snapshot>::new();
    let mut changed = false;
    let mut code = vec![];
    let mut steps = expanded.code.iter().peekable();
    let types = &mut expanded.locals;
    while let Some(step) = steps.next() {
        match step {
            Step::Call(
                c @ Call {
                    op: Op::Pack(names),
                    ..
                },
            ) if eligible(defs, c) => {
                if let Some(Step::Set(dst)) = steps.peek().copied() {
                    if types[*dst as usize] != c.ret {
                        return None;
                    }
                    let base = types.len() as u32;
                    types.extend_from_slice(&c.args);
                    let width = c.args.len();
                    bind(&mut code, base, width);
                    saved.insert(
                        *dst,
                        Snapshot {
                            base,
                            names: names.clone(),
                            width,
                        },
                    );
                    steps.next();
                    changed = true;
                    continue;
                }
            }
            Step::Get(src) if saved.contains_key(src) => {
                let value = &saved[src];
                match steps.next()? {
                    Step::Set(dst) if types[*src as usize] == types[*dst as usize] => {
                        saved.insert(*dst, value.clone());
                    }
                    Step::Call(Call {
                        op: Op::Field(key),
                        args,
                        ret,
                    }) if args.as_slice() == std::slice::from_ref(&types[*src as usize]) => {
                        let slot = value.field(key)?;
                        if *ret != types[slot as usize] {
                            return None;
                        }
                        code.push(Step::Get(slot));
                    }
                    Step::Drop => {}
                    _ => return None,
                }
                continue;
            }
            Step::Set(dst) => {
                saved.remove(dst);
            }
            _ => {}
        }
        code.push(step.clone());
    }
    expanded.code = code;
    changed.then_some(())
}

pub(super) fn simplify(p: &mut Program) {
    let leaves = p
        .methods
        .iter()
        .filter(|m| leaf(&p.defs, m))
        .map(|m| (m.name.clone(), m.clone()))
        .collect::<BTreeMap<_, _>>();
    let (_, observers) = p.handle_graph();
    let mut inlined = BTreeSet::new();
    for (method, observed) in p.methods.iter_mut().zip(observers) {
        if observed
            || method.iteration.is_some()
            || method.sum_source.is_some()
            || method.code.len() > 512
        {
            continue;
        }
        let Some(mut plan) = expand(&p.defs, &leaves, method) else {
            continue;
        };
        if replace(&p.defs, &mut plan).is_some() {
            method.locals = plan.locals;
            method.code = plan.code;
            inlined.extend(plan.inlined);
        }
    }
    if !inlined.is_empty() {
        proof::keep_referenced(p, &mut inlined);
        p.methods.retain(|m| !inlined.contains(&m.name));
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/aggregates.rs"]
mod tests;
