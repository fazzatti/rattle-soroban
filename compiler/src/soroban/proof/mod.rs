//! Two checks share the typed vocabulary. The Rattle projection is made
//! from the source program. The independent SMT pass runs only after lifting
//! the actual final module and validating all of its adapters.
mod collections;
mod diagnostic;
mod effects;
mod execute;
mod iteration;
mod math;
mod projection;
mod scope;
mod solve;

use super::*;
use std::rc::Rc;
use z3::{
    ast::{Ast, Bool, Int},
    FuncDecl, Sort,
};

#[derive(Clone)]
struct Value {
    ty: Ty,
    raw: Int,
    term: Rc<Term>,
}

enum Term {
    Input,
    Choice(Bool, Value, Value),
    Collection(String, Vec<Value>, Int),
    Record(Vec<(String, Value)>),
    Bytes(Vec<u8>),
    Wrapped(Value),
    // Keep the original value and the presence bit together through old()
    // and local bindings. Unwrapping the same entry in code and a claim
    // must give the Rattle arithmetic projection the same scalar input.
    Stored(Bool, Value),
    // Result of testing a stored Option. Preserve which item is present
    // through an if-let expression, independently of the chosen fallback.
    Present(Value),
    Constant(String),
    Binary(String, Value, Value),
}

impl Value {
    fn present(&self) -> Bool {
        if matches!(self.ty, Ty::Result(..)) {
            self.raw.gt(0)
        } else {
            self.raw.ne(0)
        }
    }
    fn atom(ty: Ty, raw: Int) -> Self {
        Self {
            ty,
            raw,
            term: Rc::new(Term::Input),
        }
    }
    fn constant(ty: Ty, n: &str) -> Self {
        Self {
            ty,
            raw: n.parse().unwrap(),
            term: Rc::new(Term::Constant(n.into())),
        }
    }
    fn void() -> Self {
        Self::constant(Ty::Void, "0")
    }
    fn test(&self) -> Bool {
        self.raw.eq(1)
    }
    fn eq(&self, other: &Self) -> Bool {
        self.raw.eq(&other.raw)
    }
    fn boolean(test: Bool) -> Self {
        Self::atom(Ty::Bool, test.ite(&Int::from(1), &Int::from(0)))
    }
    fn branch(cond: &Bool, yes: &Self, no: &Self) -> Self {
        let mut v = Self::choose(cond, yes, no);
        if yes.ty == no.ty
            && (yes.ty.integer().is_some() || matches!(yes.ty, Ty::Tuple(_) | Ty::Named(_)))
            && yes.raw != no.raw
            && cond.simplify().as_bool().is_none()
        {
            v.term = Rc::new(Term::Choice(cond.simplify(), yes.clone(), no.clone()));
        }
        v
    }
    fn choose(cond: &Bool, yes: &Self, no: &Self) -> Self {
        if yes.raw == no.raw {
            return yes.clone();
        }
        match cond.simplify().as_bool() {
            Some(true) => yes.clone(),
            Some(false) => no.clone(),
            None if yes.ty == Ty::Bool && no.ty == Ty::Bool && no.raw.as_i64() == Some(0) => {
                Self::boolean(all(&[cond.clone(), yes.test()]))
            }
            None if yes.ty == no.ty
                && matches!(yes.ty, Ty::Map(..) | Ty::Vec(_) | Ty::Bytes | Ty::BytesN(_)) =>
            {
                Self {
                    ty: yes.ty.clone(),
                    raw: cond.ite(&yes.raw, &no.raw),
                    term: Rc::new(Term::Choice(cond.clone(), yes.clone(), no.clone())),
                }
            }
            None => Self::atom(yes.ty.clone(), cond.ite(&yes.raw, &no.raw)),
        }
    }
}

fn all(xs: &[Bool]) -> Bool {
    Bool::and(xs)
}
fn any(xs: &[Bool]) -> Bool {
    Bool::or(xs)
}
fn boolean(b: bool) -> Bool {
    Bool::from_bool(b)
}

fn function(name: &str, params: &[Value]) -> Int {
    let sort = Sort::int();
    let args = params
        .iter()
        .map(|v| &v.raw as &dyn Ast)
        .collect::<Vec<_>>();
    FuncDecl::new(name, &vec![&sort; args.len()], &sort)
        .apply(&args)
        .as_int()
        .unwrap()
}

#[derive(Clone)]
struct Effect {
    active: Bool,
    op: Op,
    args: Vec<Value>,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Body,
    Precondition,
    Before,
    After,
}

struct Frame {
    locals: Vec<Value>,
    live: Bool,
    returned: Vec<(Bool, Value)>,
}

// More than one application or condition may occupy the same source line.
// Keep identity through solving. Frame and trace constraints are collective.
#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Rule(usize),
    Group(&'static str),
}

struct Obligation {
    origin: Origin,
    label: String,
    holds: Bool,
}

struct Execution<'a> {
    program: &'a Program,
    method: &'a Method,
    item: Option<&'a str>,
    key_case: Option<projection::KeyCase>,
    phase: Phase,
    args: Vec<Value>,
    result: Value,
    domain: Vec<Bool>,
    guards: Vec<Bool>,
    trial: Option<Vec<Bool>>,
    effects: Vec<Effect>,
    stack: Vec<String>,
    obligations: Vec<Obligation>,
    current_rule: usize,
    premises: Vec<Bool>,
    claims: Vec<Value>,
    equalities: Vec<(Value, Value)>,
    responses: Vec<Value>,
    declared_responses: Vec<Option<(Bool, Value)>>,
    constants: BTreeMap<Vec<u8>, i64>,
    steps: usize,
    branches: usize,
    fresh: usize,
}

impl<'a> Execution<'a> {
    fn run(program: &'a Program, m: &'a Method, item: Option<&'a str>) -> Res<Self> {
        Self::evaluate(program, m, item, None)
    }

    fn evaluate(
        program: &'a Program,
        m: &'a Method,
        item: Option<&'a str>,
        key_case: Option<projection::KeyCase>,
    ) -> Res<Self> {
        let mut x = Self {
            program,
            method: m,
            item,
            key_case,
            phase: Phase::Body,
            args: vec![],
            result: Value::void(),
            domain: vec![],
            guards: vec![],
            trial: None,
            effects: vec![],
            stack: vec![],
            obligations: vec![],
            current_rule: 0,
            premises: vec![],
            claims: vec![],
            equalities: vec![],
            responses: vec![],
            declared_responses: vec![],
            constants: BTreeMap::new(),
            steps: 0,
            branches: 0,
            fresh: 0,
        };
        if m.rules.is_empty() {
            return Err(format!("{} needs a specification. Add a postcondition or an explicit frame such as reads {{}}.",m.name));
        }
        for (name, t) in &program.defs.functions[&m.name].args {
            let v = x.input(t, Int::new_const(format!("arg_{name}")));
            x.args.push(v);
        }
        if let Some(index) = item {
            let v = x.input(&Ty::U32, Int::new_const(format!("arg_{index}")));
            x.args.push(v);
        }
        x.result = x.invoke(m, x.args.clone(), boolean(true))?;
        // At a contract boundary Soroban rolls back a returned Error.
        // Local functions may inspect and recover from the very same value.
        let failure = x.has_wire_tag(&x.result, &Ty::Error);
        if failure.simplify().as_bool() != Some(false) {
            x.guard(&boolean(true), failure.not());
        }
        x.check_effects()?;
        Ok(x)
    }

    fn input(&mut self, ty: &Ty, raw: Int) -> Value {
        let value = Value::atom(ty.clone(), raw);
        if let Some(restriction) = math::range(&value) {
            self.domain.push(restriction)
        }
        if let Ty::Option(inner) = ty {
            // A present SDK option has exactly the payload's wire value.
            // Re-wrapping the decoded input must give back the same option.
            // In particular, Some(0) and None stay distinct.
            let payload = function(&format!("unbox_{inner:?}"), std::slice::from_ref(&value));
            let payload = Value::atom(*inner.clone(), payload);
            let boxed = function(&format!("box_{ty:?}_{inner:?}"), &[payload]);
            self.domain
                .push(value.present().implies(boxed.eq(&value.raw)));
        }
        if let Ty::Named(id) = ty {
            let allowed = match &self.program.defs.types[id] {
                Data::Enum(codes, _) => codes
                    .values()
                    .map(|n| value.raw.eq(*n as i64))
                    .collect::<Vec<_>>(),
                Data::Union(cases) => {
                    let tag = execute::field(&value, "0");
                    cases
                        .keys()
                        .map(|k| tag.eq(self.data(&Ty::Symbol, k.as_bytes()).raw))
                        .collect()
                }
                _ => return value,
            };
            self.domain.push(any(&allowed));
        }
        if matches!(
            ty,
            Ty::Bytes | Ty::String | Ty::Symbol | Ty::Map(..) | Ty::Vec(_)
        ) {
            let limit = if *ty == Ty::Symbol { 32 } else { u32::MAX };
            let length = collections::len(&value);
            self.domain
                .push(all(&[length.ge(0), length.le(limit as i64)]));
        }
        value
    }

    fn fresh(&mut self, ty: &Ty, id: &str) -> Value {
        self.fresh += 1;
        self.input(ty, Int::new_const(format!("host_{id}_{}", self.fresh)))
    }

    fn guard(&mut self, active: &Bool, condition: Bool) {
        if let Some(conditions) = &mut self.trial {
            conditions.push(condition);
            return;
        }
        let g = active.implies(condition);
        if self.phase == Phase::Body {
            let guard = g.simplify();
            if guard.decl().kind() == z3::DeclKind::And {
                self.guards
                    .extend(guard.children().iter().map(|v| v.as_bool().unwrap()));
            } else {
                self.guards.push(guard)
            }
        } else {
            self.obligations.push(Obligation {
                origin: Origin::Rule(self.current_rule),
                label: "undefined specification expression".into(),
                holds: if self.phase == Phase::Precondition {
                    all(&self.premises).implies(g)
                } else {
                    all(&self.guards).implies(g)
                },
            })
        }
    }

    fn track(&mut self, live: &Bool, op: &Op, args: &[Value]) {
        if self.phase == Phase::Body {
            self.effects.push(Effect {
                active: live.clone(),
                op: op.clone(),
                args: args.to_vec(),
            })
        }
    }
}

fn exports(p: &Program) -> impl Iterator<Item = &Method> {
    p.methods
        .iter()
        .filter(|m| p.defs.functions[&m.name].public)
}

pub(super) fn model(p: &Program, target: Option<&str>) -> Res<(String, Vec<crate::Callees>)> {
    let plan = scope::plan(p, target)?;
    let mut source = String::from("#![dialect(Rust)]\n");
    for unit in iteration::units(p, &plan.entries)? {
        let x = Execution::run(p, &unit.method, unit.item)?;
        projection::project(&mut source, &x)?;
    }
    Ok((source, plan.calls))
}

pub(super) fn verify(
    mut program: Program,
    wasm: &[u8],
    specs: &[Contract],
    scope: crate::verifier::Scope<'_>,
    report: Option<crate::report::Report>,
) -> crate::verifier::Result<()> {
    use std::fs;
    backend::decode(&mut program, wasm)?;
    let hash = crate::verifier::digest(wasm);
    if let Some(r) = report {
        r.module(&hash, wasm.len())
    }
    let mut proofs = vec![];
    let plan = scope::plan(&program, scope.target())?;
    let units = iteration::units(&program, &plan.entries)?;
    for unit in &units {
        let m = &*unit.method;
        let x = Execution::run(&program, m, unit.item)?;
        let proof = x.prove(&hash, scope.target().is_some())?;
        proofs.push((
            m,
            proof,
            x.branches,
            x.claims.len(),
            !x.premises.is_empty(),
            unit.item.is_some(),
        ));
    }
    if let crate::verifier::Scope::Contract(Some(dir)) = scope {
        fs::create_dir_all(dir)?;
        for (m, proof, _, _, _, item) in &proofs {
            let suffix = if *item { ".item" } else { "" };
            fs::write(dir.join(format!("{}{suffix}.smt2", m.name)), proof)?;
        }
        fs::write(
            dir.join("spec.json"),
            serde_json::to_string_pretty(specs)? + "\n",
        )?;
    }
    if let Some(r) = report {
        let mut iter = proofs.into_iter().peekable();
        while let Some((m, _, mut branches, mut ensures, partial, _)) = iter.next() {
            let item = iter.next_if(|proof| proof.5);
            if let Some((_, _, step_branches, step_ensures, _, _)) = &item {
                branches += step_branches;
                ensures += step_ensures;
            }
            r.typed(&m.name, branches, ensures, partial);
            diagnostic::conditions(m);
            if let Some((step, ..)) = item {
                println!("    For each item");
                diagnostic::conditions(step);
            }
        }
    }
    Ok(())
}
