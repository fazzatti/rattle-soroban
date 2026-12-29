//! For a final vector loop, check the prelude once, then re-enter with
//! arbitrary storage and an arbitrary in-range index. No mutable locals
//! carry state between steps. A checked unsigned sum can carry an
//! accumulator when its separate induction proof succeeds. A nonterminal
//! SDK vector fold has its own proof of the frame and cursor invariant.
use super::*;
use std::borrow::Cow;

mod delegation;
pub(super) mod fold;
mod membership;
mod pairs;
mod signed;
mod summation;
mod vector;
pub(super) mod zip;
pub(in crate::soroban) use summation::lower_sums;

// An induction cursor ranges over a symbolic vector. Match the value
// selected by a typed load to the raw word at that exact position, and
// check its decode guard independently of the generated loop controls.
fn vector_read(input: &Value, index: &Value, ty: &Ty) -> (Bool, Value) {
    let word = collections::at(input, index, &Ty::Val);
    if *ty == Ty::Val {
        return (boolean(true), word);
    }
    let args = std::slice::from_ref(&word);
    let valid = function(&format!("accepts_{ty:?}"), args).ne(0);
    let item = Value::atom(ty.clone(), function(&format!("unbox_{ty:?}"), args));
    (valid, item)
}

impl Method {
    pub(super) fn is_policy(&self) -> bool {
        matches!(
            self.iteration.as_ref().map(|i| &i.kind),
            Some(Traversal::Policy { .. })
        )
    }
}

pub(super) struct Unit<'a> {
    pub method: Cow<'a, Method>,
    pub item: Option<&'a str>,
    // Exact negated statements discharged before accepting a summary.
    pub(super) induction: Vec<(&'static str, Bool)>,
}

impl Unit<'_> {
    pub(super) fn laws(&mut self) -> crate::verifier::Result<()> {
        let lemmas = self
            .method
            .rules
            .iter()
            .flat_map(|r| &r.lemmas)
            .collect::<BTreeSet<_>>();
        for lemma in lemmas {
            let (name, violation) = match lemma {
                Lemma::Transfer if self.item.is_some() => ("transfer-prefix", economics::prefix()),
                Lemma::Transfer => continue,
                Lemma::Price => ("price-bounds", economics::price()),
            };
            solve::require_induction(name, &violation)?;
            self.induction.push((name, violation));
        }
        Ok(())
    }

    pub(super) fn save_induction(
        &self,
        dir: &std::path::Path,
        hash: &str,
        queries: &mut BTreeMap<String, String>,
    ) -> crate::verifier::Result<()> {
        if self.induction.is_empty() {
            return Ok(());
        }
        let dir = dir.join("induction").join(&self.method.name);
        std::fs::create_dir_all(&dir)?;
        for (kind, violation) in &self.induction {
            let label = format!("{} induction {kind}", self.method.name);
            let query = solve::archive(std::slice::from_ref(violation), hash, &label, false)?;
            std::fs::write(dir.join(format!("{kind}.smt2")), &query)?;
            queries.insert(
                format!("induction/{}/{kind}.smt2", self.method.name),
                crate::verifier::digest(query.as_bytes()),
            );
        }
        Ok(())
    }
}

pub(super) fn units<'a>(p: &'a Program, entries: &[&'a Method]) -> Res<Vec<Unit<'a>>> {
    let mut units = vec![];
    for &m in entries {
        if let Some(plan) = &m.iteration {
            if let Traversal::Pairs { remaining, .. } = &plan.kind {
                units.extend(pairs::units(p, m, plan, *remaining)?);
                continue;
            }
            if plan.kind == Traversal::Signatures {
                units.extend(signed::units(p, m, plan)?);
                continue;
            }
            if plan.kind == Traversal::Membership {
                units.extend(membership::units(p, m, plan)?);
                continue;
            }
            let (entry, item) = split(p, m, plan)?;
            units.push(Unit {
                method: Cow::Owned(entry),
                item: None,
                induction: vec![],
            });
            units.push(Unit {
                method: Cow::Owned(item),
                item: Some(&plan.index),
                induction: vec![],
            });
        } else if let Some(unit) = summation::summary(p, m)? {
            units.push(unit);
        } else {
            units.push(Unit {
                method: Cow::Borrowed(m),
                item: None,
                induction: match zip::recognize(p, m) {
                    Some(plan) => plan.induction(p, m)?,
                    None => {
                        let fold = fold::induction(p, m)?;
                        if fold.is_empty() {
                            execute::debug::induction(p, m)?
                        } else {
                            fold
                        }
                    }
                },
            });
        }
    }
    Ok(units)
}

// Only the arguments, loop controls and current element may enter a step.
// Other locals must be assigned on every path before a read. A bounded
// inner loop can run zero times, so writes in its body do not escape.
fn independent(
    code: &[Step],
    args: u32,
    writable: &std::ops::Range<u32>,
    defined: &mut BTreeSet<u32>,
) -> bool {
    code.iter().all(|s| match s {
        Step::Get(k) => *k < args || defined.contains(k),
        Step::Set(k) if writable.contains(k) => {
            defined.insert(*k);
            true
        }
        Step::If(a, b) => {
            let mut other = defined.clone();
            let valid = independent(a, args, writable, defined)
                && independent(b, args, writable, &mut other);
            defined.retain(|k| other.contains(k));
            valid
        }
        Step::Bounded(test, body, _) => {
            independent(test, args, writable, defined)
                && independent(body, args, writable, &mut defined.clone())
        }
        Step::Block(body) => independent(body, args, writable, defined),
        Step::Call(_) | Step::Invoke(_) | Step::Drop => true,
        _ => false,
    })
}

// The executable prologue must only check and restore each parameter.
fn prologue(signature: &Signature) -> Code {
    let mut code = vec![];
    for (slot, (_, ty)) in signature.args.iter().enumerate() {
        let input = Expr::one(ty.clone(), Step::Get(slot as u32));
        code.extend(Expr::call(Op::Check, vec![input], ty.clone()).code);
        code.push(Step::Set(slot as u32));
    }
    code
}

fn split(p: &Program, m: &Method, plan: &Iteration) -> Res<(Method, Method)> {
    if plan.kind == Traversal::Delegated {
        return delegation::split(p, m, plan);
    }
    let signature = &p.defs.functions[&m.name];
    let args = signature.args.len() as u32;
    let invalid = "expected a terminal vector loop with a fixed index increment";
    let Some((_, ty @ Ty::Vec(element))) = signature.args.get(plan.collection as usize) else {
        return Err(invalid.into());
    };
    let mut code = prologue(signature);
    let tail = m.code.strip_prefix(&code[..]).ok_or(invalid)?;
    let [prefix @ .., zero, Step::Set(index), Step::Get(vector), len, Step::Set(bound), Step::While(test, body)] =
        tail
    else {
        return Err(invalid.into());
    };
    if *index < args
        || index.checked_add(1) != Some(*bound)
        || m.locals.get(*index as usize) != Some(&Ty::U32)
        || m.locals.get(*bound as usize) != Some(&Ty::U32)
        || *zero != Expr::literal(Ty::U32, 0).code[0]
        || !matches!(len, Step::Call(Call { op: Op::Host(id) | Op::ExplicitHost(id), args, ret: Ty::U32 })
            if id == "vec_len" && args == std::slice::from_ref(ty))
    {
        return Err(invalid.into());
    }
    let slot = |n| Expr::one(Ty::U32, Step::Get(n));
    let condition = Expr::call(
        Op::Arithmetic("<".into()),
        vec![slot(*index), slot(*bound)],
        Ty::Bool,
    );
    let advance = Expr::call(
        Op::Arithmetic("+".into()),
        vec![slot(*index), Expr::literal(Ty::U32, 1)],
        Ty::U32,
    );
    let mut suffix = vec![Step::Drop];
    suffix.extend(advance.code);
    suffix.push(Step::Set(*index));
    suffix.extend(Expr::void().code);
    let step = body
        .strip_suffix(&suffix[..])
        .filter(|_| *test == condition.code)
        .ok_or(invalid)?;

    // Move the proof-only index out of the first scratch slot before
    // restoring the iterator snapshot, which may occupy that same slot.
    code.extend([Step::Get(args), Step::Set(*index)]);
    let mut defined = BTreeSet::from([*index, *bound]);
    let mut local = bound + 1;
    let (prelude, end, step) = if *vector == plan.collection {
        (prefix, *index, step)
    } else {
        // Vec::iter saves the input once. Require that exact copy, use
        // it for both length and lookup, and bind the unmodified element
        // before the user's body. No other access to the saved slot is legal.
        let [prelude @ .., Step::Get(source), Step::Set(saved)] = prefix else {
            return Err(invalid.into());
        };
        if *source != plan.collection
            || saved != vector
            || *saved < args
            || saved.checked_add(1) != Some(*index)
            || m.locals.get(*saved as usize) != Some(ty)
            || m.locals.get(local as usize) != Some(element.as_ref())
        {
            return Err(invalid.into());
        }
        let snapshot = Expr::one(ty.clone(), Step::Get(*saved));
        let mut fetch = Expr::call(
            Op::Host("vec_get".into()),
            vec![snapshot, slot(*index)],
            element.as_ref().clone(),
        )
        .code;
        fetch.push(Step::Set(local));
        let rest = step.strip_prefix(&fetch[..]).ok_or(invalid)?;
        code.extend([Step::Get(*source), Step::Set(*saved)]);
        defined.insert(local);
        local += 1;
        (prelude, *saved, rest)
    };
    if !independent(prelude, args, &(args..end), &mut BTreeSet::new())
        || !independent(step, args, &(local..m.locals.len() as u32), &mut defined)
    {
        return Err("item loops cannot carry local state, reassign inputs, return early or nest unbounded loops".into());
    }
    let mut entry = m.clone();
    entry.iteration = None;
    entry.code.pop();
    entry.code.extend(Expr::void().code);
    // Re-establish the exact length independent of prelude conditions.
    // Since i < len <= u32::MAX, the checked increment cannot overflow.
    code.extend([Step::Get(*vector), len.clone(), Step::Set(*bound)]);
    code.extend(Expr::call(Op::Assert, vec![condition], Ty::Void).code);
    code.push(Step::Drop);
    code.extend_from_slice(body);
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

#[cfg(test)]
#[path = "../../../tests/internal/iteration.rs"]
mod tests;
