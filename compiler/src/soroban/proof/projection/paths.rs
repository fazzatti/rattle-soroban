//! A branch in the postcondition can test the same argument as the code
//! with a different expression. Partition unsigned scalar inputs at every
//! comparison boundary. Each open interval and singleton then has constant
//! truth values for all the comparisons, and hence for all the decisions.
//! Keep the argument symbolic in arithmetic on both sides of the equation.
use super::*;
use z3::DeclKind;

#[derive(Default)]
pub(super) struct Case {
    pub decisions: Vec<(Bool, bool)>,
    pub substitutions: Vec<(Int, Int)>,
    range: Option<(Int, u128, u128)>,
}

impl Case {
    pub fn constrain(&self, scalar: &mut Scalar) {
        if let Some((arg, lo, hi)) = &self.range {
            if let Some(i) = scalar.inputs.iter().position(|x| x == arg) {
                if lo == hi {
                    scalar.bounds.push(format!("v{i} ≡ {lo}"));
                } else {
                    scalar.bounds.push(format!("{lo} ≤ v{i}"));
                    scalar.bounds.push(format!("v{i} ≤ {hi}"));
                }
            }
        }
    }
}

fn boundaries(tests: &[Bool], arg: &Int, max: u128) -> Option<Vec<u128>> {
    let mut starts = BTreeSet::from([0]);
    let mut pending = tests.to_vec();
    let mut count = 0;
    while let Some(t) = pending.pop() {
        count += 1;
        if count > 128 {
            return None;
        }
        match t.decl().kind() {
            DeclKind::And | DeclKind::Or | DeclKind::Not => {
                pending.extend(t.children().into_iter().map(|x| x.as_bool().unwrap()));
            }
            DeclKind::Eq | DeclKind::Ge | DeclKind::Le | DeclKind::Gt | DeclKind::Lt => {
                let operands = t.children();
                let (Some(a), Some(b)) = (operands[0].as_int(), operands[1].as_int()) else {
                    return None;
                };
                let constant = if a == *arg {
                    b
                } else if b == *arg {
                    a
                } else {
                    return None;
                };
                let n = u128::from(constant.as_u64()?);
                if n <= max {
                    starts.insert(n);
                }
                if n < max {
                    starts.insert(n + 1);
                }
            }
            _ => return None,
        }
    }
    Some(starts.into_iter().collect())
}

fn partition(tests: &[Bool], args: &[Value], ty: &Ty) -> Option<Vec<Case>> {
    if tests.is_empty() || !matches!(ty, Ty::U32 | Ty::U64 | Ty::U128) {
        return None;
    }
    let max: u128 = ty.bounds().1.parse().unwrap();
    let (arg, starts) = args
        .iter()
        .filter(|a| &a.ty == ty)
        .find_map(|a| boundaries(tests, &a.raw, max).map(|ns| (&a.raw, ns)))?;
    let mut out = vec![];
    for (i, &lo) in starts.iter().enumerate() {
        let hi = starts.get(i + 1).map_or(max, |k| k - 1);
        let point = lo.to_string().parse::<Int>().unwrap();
        let decisions = tests
            .iter()
            .map(|test| {
                let selected = test
                    .substitute(&[(arg, &point)])
                    .simplify()
                    .as_bool()
                    .unwrap();
                (test.clone(), selected)
            })
            .collect();
        out.push(Case {
            substitutions: vec![],
            decisions,
            range: Some((arg.clone(), lo, hi)),
        });
    }
    Some(out)
}

// Three-way comparisons often test equality indirectly (for example,
// comparing Ordering to Equal). Replace only the relations between
// two fixed arguments with their truth values in each order. A case is
// usable only if this eliminates every decision, on both sides. Neither
// argument is replaced with a sample value in the generated theorem.
fn three_way(tests: &[Bool], args: &[Value]) -> Option<Vec<Case>> {
    ordered(tests, args, &[])
}

// Only a precondition simplified to false under the exact order can
// exclude that row from an ensures clause. A symbolic length, host
// result or unrelated condition is never treated as an exclusion.
fn ordered(tests: &[Bool], args: &[Value], premises: &[Bool]) -> Option<Vec<Case>> {
    let mut pending = tests
        .iter()
        .map(|test| z3::ast::Dynamic::from_ast(test))
        .collect::<Vec<_>>();
    let mut remaining = 128usize;
    let (a, b) = loop {
        remaining = remaining.checked_sub(1)?;
        let node = pending.pop()?;
        let children = node.children();
        if matches!(
            node.decl().kind(),
            DeclKind::Eq | DeclKind::Le | DeclKind::Ge | DeclKind::Lt | DeclKind::Gt
        ) {
            if let (Some(a), Some(b)) = (children[0].as_int(), children[1].as_int()) {
                if a != b && args.iter().any(|v| v.raw == a) && args.iter().any(|v| v.raw == b) {
                    break (a, b);
                }
            }
        }
        pending.extend(children);
    };
    let mut out = vec![];
    for order in [-1, 0, 1] {
        let mut terms = vec![];
        for (x, y, k) in [(&a, &b, order), (&b, &a, -order)] {
            terms.extend([
                (x.eq(y), boolean(k == 0)),
                (x.lt(y), boolean(k < 0)),
                (x.le(y), boolean(k <= 0)),
                (x.gt(y), boolean(k > 0)),
                (x.ge(y), boolean(k >= 0)),
            ]);
        }
        let replacements = terms.iter().map(|(x, v)| (x, v)).collect::<Vec<_>>();
        if premises
            .iter()
            .any(|pre| pre.substitute(&replacements).simplify().as_bool() == Some(false))
        {
            continue;
        }
        let mut decisions = vec![];
        for test in tests {
            let bit = test.substitute(&replacements).simplify().as_bool()?;
            decisions.push((test.clone(), bit));
        }
        // A tie can select different operands on the two sides. Give
        // the equal inputs a single symbolic name in this branch only.
        // Neither strict order may identify them.
        out.push(Case {
            substitutions: if order == 0 {
                vec![(a.clone(), b.clone())]
            } else {
                vec![]
            },
            decisions,
            range: None,
        });
    }
    (!out.is_empty()).then_some(out)
}

// A match on a discriminant can guard an independent payload
// comparison. First partition the discriminant. Substitute only the
// boolean decisions known throughout each interval, never a sample
// discriminant in a payload expression. Then enumerate every assignment
// to the remaining distinct tests. This keeps equivalent comparisons in
// a method and its postcondition on the same arm, even below an ite.
fn mixed(tests: &[Bool], args: &[Value], ty: &Ty) -> Option<Vec<Case>> {
    let arg = args
        .iter()
        .filter(|a| &a.ty == ty)
        .map(|arg| {
            let simple = tests
                .iter()
                .filter(|t| boundaries(std::slice::from_ref(*t), &arg.raw, u128::MAX).is_some())
                .cloned()
                .collect::<Vec<_>>();
            (arg, simple)
        })
        .max_by_key(|(_, ts)| ts.len())?;
    let (arg, simple) = arg;
    if simple.len() < 2 {
        return None;
    }
    let mut out = vec![];
    for fixed in partition(&simple, std::slice::from_ref(arg), ty)? {
        let values = fixed
            .decisions
            .iter()
            .map(|(_, v)| boolean(*v))
            .collect::<Vec<_>>();
        let bindings = fixed
            .decisions
            .iter()
            .zip(&values)
            .map(|((t, _), val)| (t, val))
            .collect::<Vec<_>>();
        let reduced = tests
            .iter()
            .map(|t| t.substitute(&bindings).simplify())
            .collect::<Vec<_>>();
        let mut free = vec![];
        for t in &reduced {
            if t.as_bool().is_none() && !free.contains(&t) {
                free.push(t);
            }
        }
        // An SDK min keeps the first operand on a tie, whereas an
        // equivalent conditional may use the second. Once the discriminant
        // is fixed, partition one remaining comparison in both directions
        // together. Only use it when every decision is resolved.
        if free.len() > 1 {
            if let Some(orders) = three_way(&reduced, args) {
                if out.len() + orders.len() > 16 {
                    return None;
                }
                for mut case in orders {
                    for ((test, _), original) in case.decisions.iter_mut().zip(tests) {
                        *test = original.clone();
                    }
                    case.range = fixed.range.clone();
                    out.push(case);
                }
                continue;
            }
        }
        if free.len() > 3 || out.len() + (1 << free.len()) > 16 {
            return None;
        }
        for branch in 0..(1 << free.len()) {
            let decisions = tests
                .iter()
                .zip(&reduced)
                .map(|(t, r)| {
                    let bit = r.as_bool().unwrap_or_else(|| {
                        let pos = free.iter().position(|p| *p == r).unwrap();
                        branch & (1 << pos) != 0
                    });
                    (t.clone(), bit)
                })
                .collect();
            out.push(Case {
                substitutions: vec![],
                decisions,
                range: fixed.range.clone(),
            });
        }
    }
    Some(out)
}

pub(super) fn substitute(value: &Int, substitutions: &[(Int, Int)]) -> Int {
    let bindings = substitutions
        .iter()
        .map(|(arg, value)| (arg, value))
        .collect::<Vec<_>>();
    value.substitute(&bindings).simplify()
}

// An array lookup can contain a guard below the projection's scalar
// tree. Enumerate actual Boolean arguments only when this fully resolves
// the values on both sides. Keep each arithmetic operation and its bound
// in the model. Other inputs are never instantiated at example values.
fn boolean_cases(left: &Value, right: &Value, args: &[Value]) -> Option<Vec<Case>> {
    if !matches!(&*left.term,Term::Binary(op,..) if matches!(op.as_str(),"+"|"-"|"*")) {
        return None;
    }
    let args = args.iter().filter(|v| v.ty == Ty::Bool).collect::<Vec<_>>();
    if args.is_empty() || args.len() > 3 {
        return None;
    }
    let mut out = vec![];
    for branch in 0usize..(1 << args.len()) {
        let substitutions = args
            .iter()
            .enumerate()
            .map(|(i, v)| (v.raw.clone(), Int::from(((branch >> i) & 1) as i64)))
            .collect::<Vec<_>>();
        for value in [left, right] {
            substitute(&value.raw, &substitutions).as_i64()?;
        }
        out.push(Case {
            substitutions,
            ..Case::default()
        });
    }
    Some(out)
}

pub(super) fn cases(left: &Value, right: &Value, args: &[Value], premises: &[Bool]) -> Vec<Case> {
    let mut tests = vec![];
    decisions(left, &mut tests, &mut Default::default());
    let count = tests.len();
    if count == 0 {
        if let Some(rows) = boolean_cases(left, right, args) {
            return rows;
        }
    }
    if count > 0 {
        decisions(right, &mut tests, &mut Default::default());
        if tests.len() <= 8 {
            if let Some(cases) = partition(&tests, args, &left.ty)
                .or_else(|| {
                    (tests.len() > count || count > 1)
                        .then(|| ordered(&tests, args, premises))
                        .flatten()
                })
                .or_else(|| (count > 3).then(|| mixed(&tests, args, &left.ty)).flatten())
            {
                return cases;
            }
        }
    }
    // Untyped or unrelated tests retain the conservative independent
    // branch expansion. More than three would exceed its theorem budget.
    tests.truncate(if count > 3 { 0 } else { count });
    (0..(1 << tests.len()))
        .map(|branch| Case {
            substitutions: vec![],
            decisions: tests
                .iter()
                .enumerate()
                .map(|(j, b)| (b.clone(), branch & (1 << j) != 0))
                .collect(),
            range: None,
        })
        .collect()
}

#[cfg(test)]
#[path = "../../../../tests/internal/paths.rs"]
mod tests;
