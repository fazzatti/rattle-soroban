//! Compare declarative guarantees over arbitrary common pre- and post-
//! states. Never run the candidate body here. Proving something true of
//! today's implementation would not preserve it as a promise to callers.
use super::*;

fn scalar(ty: &Ty) -> bool {
    ty.integer().is_some() || matches!(ty, Ty::Address | Ty::Bool | Ty::Void)
}

fn supported(code: &[Step]) -> bool {
    code.iter().all(|s| match s {
        Step::Get(_) | Step::Result => true,
        Step::Old(c) => supported(c),
        Step::If(a, b) => supported(a) && supported(b),
        Step::Call(c) if scalar(&c.ret) && c.args.iter().all(scalar) => match &c.op {
            Op::Literal(_) => true,
            Op::Arithmetic(op) => matches!(
                op.as_str(),
                "+" | "-" | "*" | "==" | "!=" | "<=" | "<" | ">=" | ">" | "&&" | "||"
            ),
            Op::Storage(_, op) => matches!(op.as_str(), "read" | "has"),
            _ => false,
        },
        _ => false,
    })
}

struct Relation {
    domain: Bool,
    requires: Option<Bool>,
    excludes: Bool,
    ensures: Bool,
}

fn relation(p: &Program, name: &str) -> Res<Option<Relation>> {
    let m = p.methods.iter().find(|m| m.name == name).unwrap();
    let sig = &p.defs.functions[name];
    if m.iteration.is_some() || !scalar(&sig.ret) || !sig.args.iter().all(|(_, t)| scalar(t)) {
        return Ok(None);
    }
    let mut x = Execution::new(p, m, None, None);
    x.independent_post = true;
    for (n, (_, ty)) in sig.args.iter().enumerate() {
        let value = x.input(ty, Int::new_const(format!("review_arg_{n}")));
        x.args.push(value);
    }
    x.result = x.input(&sig.ret, Int::new_const("review_result"));
    let (mut pre, mut excludes, mut post) = (vec![], vec![], vec![]);
    for rule in &m.rules {
        let (target, phase) = match rule.kind.as_str() {
            "requires" => (&mut pre, Phase::Before),
            "traps_if" => (&mut excludes, Phase::Before),
            "ensures" => (&mut post, Phase::After),
            _ => continue,
        };
        if !supported(&rule.condition) {
            return Ok(None);
        }
        target.push(x.spec(&rule.condition, phase)?.pop().unwrap().test());
    }
    // Partial operations require additional definedness implications and
    // are deliberately outside the automatic comparison fragment.
    if !x.obligations.is_empty() {
        return Ok(None);
    }
    Ok(Some(Relation {
        domain: all(&x.domain),
        requires: (!pre.is_empty()).then(|| all(&pre)),
        excludes: any(&excludes),
        ensures: all(&post),
    }))
}

pub(in crate::soroban) fn refines(
    old: &Program,
    new: &Program,
    name: &str,
) -> crate::verifier::Result<bool> {
    let (Some(a), Some(b)) = (relation(old, name)?, relation(new, name)?) else {
        return Ok(false);
    };
    if a.requires.is_some() && b.requires.is_none() {
        return Ok(false);
    }
    let valid = a.requires.unwrap_or_else(|| boolean(true));
    let preserves = all(&[
        valid.implies(b.requires.unwrap_or_else(|| boolean(true))),
        a.excludes.implies(&b.excludes),
        all(&[valid, b.excludes.not(), b.ensures]).implies(a.ensures),
    ]);
    let counterexample = solve::solver(&[a.domain, b.domain], &preserves.not())?;
    Ok(!crate::verifier::satisfiable(&counterexample, name)?)
}
