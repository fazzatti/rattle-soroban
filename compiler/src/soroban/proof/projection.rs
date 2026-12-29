//! Generate real total Rattle functions for the scalar equalities and
//! structural effects of the source. A ledger lookup or an external return
//! is a parameter. The Wasm pass checks its origin, key, aliasing and guards.
//! Rattle has no native 256-bit Soroban words. Treat unsupported subterms as
//! inputs, never as trusted claims about host arithmetic.
mod paths;
use super::*;
use std::fmt::Write;

struct Scalar {
    ty: Ty,
    signed: bool,
    inputs: Vec<Int>,
    bounds: Vec<String>,
    decisions: Vec<(Bool, bool)>,
    substitutions: Vec<(Int, Int)>,
    remaining: usize,
}

impl Scalar {
    // A lossless widening keeps the checked arithmetic tree and the
    // mathematical identities of its leaves. A wrapping cast instead
    // becomes a fresh atom at the point where truncation takes place.
    fn fits(&self, ty: &Ty) -> bool {
        matches!((ty.integer(), self.ty.integer()),
            (Some((from, sign)), Some((to, target))) if from <= to && sign == target)
    }

    fn render(&mut self, v: &Value, body: bool) -> (String, String) {
        if self.remaining == 0 {
            return (String::new(), String::new());
        }
        self.remaining -= 1;
        match v.term.as_ref() {
            Term::Choice(test, yes, no) => {
                if let Some((_, b)) = self.decisions.iter().find(|(g, _)| g == test) {
                    return self.render(if *b { yes } else { no }, body);
                }
            }
            Term::Constant(n) => {
                let logic = if self.signed {
                    if let Some(abs) = n.strip_prefix('-') {
                        format!("(pos 0 -ℤ pos {abs})")
                    } else {
                        format!("pos {n}")
                    }
                } else {
                    n.clone()
                };
                return (n.clone(), logic);
            }
            Term::Binary(op, a, b)
                if matches!(op.as_str(), "+" | "-" | "*")
                    && a.ty == b.ty
                    && self.fits(&a.ty)
                    && self.fits(&v.ty) =>
            {
                let (left, x) = self.render(a, body);
                let (right, y) = self.render(b, body);
                let expr = format!("({left} {op} {right})");
                let logic = if self.signed {
                    format!("({x} {op}ℤ {y})")
                } else {
                    format!("({x} {op} {y})")
                };
                if body {
                    let (lo, hi) = a.ty.bounds();
                    if self.signed {
                        self.bounds
                            .push(format!("pos 0 -ℤ pos {} ≤ℤ {logic}", &lo[1..]));
                        self.bounds.push(format!("{logic} ≤ℤ pos {hi}"));
                    } else if op == "-" {
                        self.bounds.push(format!("{y} ≤ {x}"));
                    } else {
                        self.bounds.push(format!("{logic} ≤ {hi}"));
                    }
                }
                return (expr, logic);
            }
            _ => {}
        }
        // Ground division, shifts and remainders can be reduced even when
        // the corresponding operation has no Rattle arithmetic encoding.
        // Keep symbolic expressions as inputs for the Wasm check.
        // Normalize index expressions as well. After unrolling, items[0+1]
        // and items[1] must name one input in the generated theorem.
        let raw = if self.substitutions.is_empty() {
            v.raw.simplify()
        } else {
            paths::substitute(&v.raw, &self.substitutions)
        };
        if v.ty.integer().is_some() {
            if let Some(n) = raw.as_i64() {
                return self.render(&Value::constant(v.ty.clone(), &n.to_string()), body);
            }
        }
        // A bounded unsigned quotient can be an arithmetic input with
        // two exact floor inequalities. This lets the source prover
        // compare overflow-safe decompositions without replacing either
        // side of the claimed equality by the other. Only a positive
        // literal denominator has this linear representation. The Wasm
        // pass still executes the actual division and checks its guard.
        let quotient = match &*v.term {
            Term::Binary(op, a, b)
                if op == "/"
                    && !self.signed
                    && a.ty == self.ty
                    && b.ty == self.ty
                    && v.ty == self.ty =>
            {
                if let Some(d) = b.raw.as_u64().filter(|d| *d > 1) {
                    let (_, lhs) = self.render(a, body);
                    Some((lhs, d))
                } else {
                    None
                }
            }
            _ => None,
        };
        let i = self
            .inputs
            .iter()
            .position(|x| x == &raw)
            .unwrap_or_else(|| {
                self.inputs.push(raw);
                self.inputs.len() - 1
            });
        let name = format!("v{i}");
        if let Some((lhs, d)) = quotient {
            self.bounds.push(format!("({name} * {d}) ≤ {lhs}"));
            self.bounds
                .push(format!("{lhs} ≤ (({name} * {d}) + {})", d - 1));
        }
        (name.clone(), name)
    }
}

fn equality(
    out: &mut String,
    (prefix, method): (&str, &str),
    index: &str,
    left: &Value,
    right: &Value,
    equalities: &[(Value, Value)],
    case: &paths::Case,
) -> Res<()> {
    let numeric = left.ty.integer();
    let (bits, signed) = numeric.unwrap_or((64, false));
    if bits > 128 {
        return Ok(());
    }
    // General equalities depending on alias cases, guards or host semantics
    // are checked by the second pass. Keep algebraic obligations independent.
    let mut s = Scalar {
        ty: left.ty.clone(),
        signed,
        inputs: vec![],
        bounds: vec![],
        decisions: case.decisions.clone(),
        substitutions: case.substitutions.clone(),
        remaining: 1024,
    };
    let (body, _) = s.render(left, true);
    let n = s.inputs.len();
    let (_, expected) = s.render(right, false);
    case.constrain(&mut s);
    for (a, b) in equalities {
        if a.ty == left.ty
            && (s.inputs.contains(&a.raw.simplify()) || s.inputs.contains(&b.raw.simplify()))
        {
            let (_, a) = s.render(a, false);
            let (_, b) = s.render(b, false);
            s.bounds.push(format!("{a} ≡ {b}"));
        }
    }
    if s.remaining == 0 {
        return Err(format!(
            "{method}: numeric expression exceeds projection limit"
        ));
    }
    if n != s.inputs.len() && !matches!(&*left.term, Term::Binary(..)) && s.bounds.is_empty() {
        return Ok(());
    }
    if numeric.is_none() && left.raw != right.raw {
        return Ok(());
    }
    let ty = format!("{}{bits}", if signed { "i" } else { "u" });
    let params = (0..s.inputs.len())
        .map(|i| format!("v{i}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        out,
        "\n#[total]\npub fn {prefix}claim_{method}_{index}({params}) -> {ty}"
    )
    .unwrap();
    for bound in &s.bounds {
        writeln!(out, "    requires {{ {bound} }}").unwrap();
    }
    writeln!(
        out,
        "    ensures {{ result ≡ {expected} }}\n{{\n    {body}\n}}"
    )
    .unwrap();
    Ok(())
}

fn decisions(v: &Value, tests: &mut Vec<Bool>, seen: &mut std::collections::HashSet<Int>) {
    if tests.len() > 8 || !seen.insert(v.raw.clone()) {
        return;
    }
    match v.term.as_ref() {
        Term::Choice(test, yes, no) => {
            if !tests.contains(test) {
                tests.push(test.clone())
            }
            decisions(yes, tests, seen);
            decisions(no, tests, seen);
        }
        Term::Binary(op, a, b) if matches!(&**op, "+" | "-" | "*" | "/") => {
            decisions(a, tests, seen);
            decisions(b, tests, seen);
        }
        _ => {}
    }
}

// A guarded equality such as a == b || balance[a] == old(balance[a]) - n
// only demands the equation when the addresses differ. Replay the symbolic
// reads in that case so a later credit of b cannot erase the debit of a in
// the arithmetic model. The Wasm proof always evaluates the original rule.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct KeyCase {
    left: Int,
    right: Int,
    same: bool,
}

impl KeyCase {
    fn guarded(v: &Value) -> Option<(Self, &Value)> {
        if let Term::Binary(op, guard, claim) = v.term.as_ref() {
            if let Term::Binary(cmp, a, b) = guard.term.as_ref() {
                if op == "||"
                    && matches!(cmp.as_str(), "==" | "!=")
                    && a.ty == Ty::Address
                    && b.ty == Ty::Address
                    && a.raw.simplify() != b.raw.simplify()
                {
                    return Some((
                        Self {
                            left: a.raw.simplify(),
                            right: b.raw.simplify(),
                            same: cmp == "!=",
                        },
                        claim,
                    ));
                }
            }
        }
        None
    }

    pub(super) fn matches(&self, a: &[Value], b: &[Value]) -> Option<bool> {
        let (a, b) = match (a, b) {
            ([a], [b]) if a.ty == Ty::Address && b.ty == Ty::Address => {
                (a.raw.simplify(), b.raw.simplify())
            }
            _ => return None,
        };
        let pair = (a == self.left && b == self.right) || (b == self.left && a == self.right);
        pair.then_some(self.same)
    }
}

pub(super) fn project(out: &mut String, x: &Execution) -> Res<()> {
    let m = x.method;
    let start = out.len();
    // Keep step obligations outside the namespace of every public
    // method. A user can legitimately export both add and each_add.
    let prefix = if m.is_policy() {
        "context_"
    } else if x.item.is_some() {
        "each_"
    } else {
        ""
    };
    let mut cases = Vec::<(KeyCase, Vec<Value>)>::new();
    for (i, v) in x.claims.iter().enumerate() {
        let mut claim_value = v;
        if let Some((key, _)) = KeyCase::guarded(v) {
            // Share repeated conditions. Bound the number of extra source
            // evaluations, as with branch projection for scalar expressions.
            if cases.len() < 8 && !cases.iter().any(|(k, _)| k == &key) {
                let part = Execution::evaluate(x.program, m, x.item, Some(key.clone()))?;
                cases.push((key.clone(), part.claims));
            }
            // Never use a guard that itself changed under specialization.
            claim_value = cases
                .iter()
                .find(|(k, _)| k == &key)
                .and_then(|(_, claims)| claims.get(i))
                .and_then(KeyCase::guarded)
                .filter(|(guard, _)| guard == &key)
                .map_or(v, |(_, rhs)| rhs);
        }
        for (part, (left, right)) in claim_value.equalities().iter().enumerate() {
            let claim = if part == 0 {
                i.to_string()
            } else {
                format!("{i}_part_{part}")
            };
            for (branch, case) in paths::cases(left, right, &x.args, &x.premises)
                .iter()
                .enumerate()
            {
                let index = if case.decisions.is_empty() && case.substitutions.is_empty() {
                    claim.clone()
                } else {
                    format!("{claim}_path_{branch}")
                };
                equality(
                    out,
                    (prefix, &m.name),
                    &index,
                    left,
                    right,
                    &x.equalities,
                    case,
                )?;
            }
        }
    }
    frame(out, x, start, prefix);
    Ok(())
}

// Every potential storage cell outside the declared frame is represented
// by a single protected counter. An increment models an access beyond that
// boundary, an unauthorized host operation or a late authorization check.
// The Wasm pass separates keys and checks all conditional paths and payloads.
fn frame(out: &mut String, x: &Execution, start: usize, prefix: &str) {
    let m = x.method;
    let mut args = Vec::new();
    let mut clauses = Vec::new();
    let mut steps = Vec::new();
    let mut violations = 0;
    let mut changed = false;
    for effect in x
        .effects
        .iter()
        .filter(|e| e.active.simplify().as_bool() == Some(true))
    {
        let kind = effect.op.category();
        let rules = m
            .rules
            .iter()
            .filter(|r| r.kind == kind || (kind == "modifies" && r.kind == "renews"));
        if matches!(kind, "requires_auth" | "validates") && changed {
            violations += 1;
        }
        if !matches!(kind, "requires_auth" | "validates" | "reads") {
            changed = true;
        }
        if kind == "reads" && rules.clone().next().is_none() {
            continue;
        }
        if matches!(kind, "modifies" | "reads" | "uses")
            && !rules
                .flat_map(|r| &r.effects)
                .any(|p| effects::matches_frame(&effect.op, &p.op))
        {
            violations += 1;
        }
    }

    for group in ["requires_auth", "calls", "emits", "validates", "authorizes"] {
        let actual = x
            .effects
            .iter()
            .filter(|e| e.op.category() == group)
            .filter(|e| e.active.simplify().as_bool() != Some(false))
            .collect::<Vec<_>>();
        let required = m
            .rules
            .iter()
            .filter(|r| r.kind == group)
            .flat_map(|r| &r.effects)
            .collect::<Vec<_>>();
        let exact = required.iter().all(|e| e.when.is_empty());
        let conditional = actual
            .iter()
            .filter(|e| e.active.simplify().as_bool().is_none())
            .count();
        if actual.is_empty() && required.is_empty() {
            continue;
        }
        // Alternative branches can implement a single declared event. In
        // that case the executable path proof establishes the count.
        if conditional > 0 && actual.len() > required.len() {
            continue;
        }
        let key = format!("n_{group}");
        args.push(format!("{key}: &mut u32"));
        clauses.push(format!("    requires {{ {key}.old ≡ 0 }}"));
        if exact && conditional == 0 {
            clauses.push(format!("    ensures {{ {key}.new ≡ {} }}", required.len()));
            for (e, requested) in actual.iter().zip(&required) {
                if e.op != requested.op {
                    violations += 1;
                }
            }
        } else {
            clauses.push(format!("    ensures {{ {key}.new ≤ {} }}", required.len()));
        }
        for _ in 0..actual.len() - conditional {
            steps.push(format!("    *{key} = *{key} + 1;"));
        }
        if conditional > 0 {
            // Any subset of the guarded sites can fire. Rattle checks
            // the declared maximum for all such counts.
            let delta = format!("enabled_{group}");
            args.push(format!("{delta}: u32"));
            clauses.push(format!("    requires {{ {delta} ≤ {conditional} }}"));
            steps.push(format!("    *{key} = *{key} + {delta};"));
        }
    }

    if args.is_empty() && violations == 0 && out.len() > start {
        return;
    }
    args.push("protected: &mut u32".to_owned());
    clauses.push("    ensures { protected.new ≡ protected.old }".to_owned());
    if violations != 0 {
        clauses.push("    requires { protected.old ≡ 0 }".to_owned());
        steps.push(format!("    *protected = *protected + {violations};"));
    }
    writeln!(
        out,
        "\n#[total]\npub fn {prefix}frame_{}({})",
        m.name,
        args.join(", ")
    )
    .unwrap();
    for clause in clauses {
        writeln!(out, "{clause}").unwrap();
    }
    writeln!(out, "{{").unwrap();
    for step in steps {
        writeln!(out, "{step}").unwrap();
    }
    writeln!(out, "}}").unwrap();
}
