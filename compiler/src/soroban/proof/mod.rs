//! Two checks share the typed vocabulary. The Rattle projection is made
//! from the source program. The independent SMT pass runs only after lifting
//! the actual final module and validating all of its adapters.
mod bits;
mod collections;
mod diagnostic;
mod economics;
mod effects;
mod evidence;
pub(super) use evidence::Evidence;
mod execute;
mod invariants;
mod iteration;
pub(super) use iteration::lower_sums;
mod lifetime;
pub mod linked;
mod math;
mod outcomes;
mod projection;
mod refinement;
#[cfg(test)]
#[path = "../../../tests/internal/verification.rs"]
mod verification_tests;
pub(super) use refinement::refines;
pub(super) use scope::plan;
mod scope;
pub(super) use scope::keep_referenced;
mod solve;
mod symbols;
mod token;
mod val;
mod witness;
pub use witness::Violation;
mod words;
mod xdr;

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
    // A register copy keeps its Val word. Host projections can allocate
    // a new relative handle even for an object with identical content.
    local_bits: Option<Int>,
}

enum Term {
    Input,
    Choice(Bool, Value, Value),
    Collection(String, Vec<Value>, Int),
    Record(Vec<(String, Value)>),
    Bytes(Vec<u8>),
    // Keep the validated length of a BytesN handle through an array,
    // slice or text view without inventing concrete contents.
    FixedBytes(u32),
    // Only explicitly constructed symbols have a known representation.
    Symbol(Value),
    // Handle identity is distinct from semantic object equality.
    Wire(Int),
    // A word assembled by the guest need not name a live host object.
    Raw(Int),
    Payload(Value),
    Wrapped(Value),
    // A constructed Result::Err carries no successful payload. Retaining
    // that fact lets an early failed return preserve a later Ok's data.
    Failure,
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
        let term = match ty {
            Ty::BytesN(n) => Term::FixedBytes(n),
            _ => Term::Input,
        };
        Self {
            ty,
            raw,
            term: Rc::new(term),
            local_bits: None,
        }
    }
    fn constant(ty: Ty, n: &str) -> Self {
        Self {
            ty,
            raw: n.parse().unwrap(),
            term: Rc::new(Term::Constant(n.into())),
            local_bits: None,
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
        Self::join(cond, &cond.simplify(), yes, no)
    }
    // All locals and the result of a branch share the same guard.
    // Reducing its expression graph once avoids revisiting every earlier
    // slice update for each independently live slot.
    fn join(cond: &Bool, reduced: &Bool, yes: &Self, no: &Self) -> Self {
        let decision = reduced.as_bool();
        let mut v = Self::select(cond, decision, yes, no);
        if yes.ty == no.ty
            && (yes.ty.integer().is_some()
                || matches!(
                    yes.ty,
                    Ty::Named(_)
                        | Ty::LocalRecord(_)
                        | Ty::LocalEnum(_)
                        | Ty::GenericEnum(_)
                        | Ty::GenericRecord(_)
                ))
            && yes.raw != no.raw
            && decision.is_none()
        {
            v.term = Rc::new(Term::Choice(reduced.clone(), yes.clone(), no.clone()));
        }
        v
    }
    fn choose(cond: &Bool, yes: &Self, no: &Self) -> Self {
        Self::select(cond, cond.simplify().as_bool(), yes, no)
    }
    fn select(cond: &Bool, decision: Option<bool>, yes: &Self, no: &Self) -> Self {
        // Scratch locals start as Void. Its mathematical zero may
        // coincide with a typed zero written only in the other arm.
        // Do not fold away the initialized type or its wire tag.
        if yes.ty == no.ty
            && yes.raw == no.raw
            && yes.local_bits == no.local_bits
            && (yes.ty != Ty::Val || Rc::ptr_eq(&yes.term, &no.term))
        {
            return yes.clone();
        }
        match decision {
            Some(true) => yes.clone(),
            Some(false) => no.clone(),
            None if yes.ty == Ty::Symbol && no.ty == Ty::Symbol => {
                Self::select_symbol(cond, yes, no)
            }
            None if yes.ty == Ty::Bool && no.ty == Ty::Bool && no.raw.as_i64() == Some(0) => {
                Self::boolean(all(&[cond.clone(), yes.test()]))
            }
            None if yes.ty == no.ty && matches!(yes.ty, Ty::Option(_)) => {
                let mut out = Self::atom(yes.ty.clone(), cond.ite(&yes.raw, &no.raw));
                // For an explicit None on one side only the other side
                // can supply the successful payload. Keep the complete
                // discriminator for is_some, unwrap and unwrap_or.
                // A successful construction excludes the void tag in
                // convert(). A lookup may itself be absent. Keep that
                // independent presence bit when simplifying its guard.
                let branch = if no.raw.as_i64() == Some(0) {
                    Some((cond.clone(), yes))
                } else if yes.raw.as_i64() == Some(0) {
                    Some((cond.not(), no))
                } else {
                    None
                };
                if let Some((selected, candidate)) = branch {
                    match &*candidate.term {
                        Term::Wrapped(value) => {
                            out.term = Rc::new(Term::Stored(selected, value.clone()));
                        }
                        Term::Stored(present, value) => {
                            let guard = all(&[selected, present.clone()]);
                            out.term = Rc::new(Term::Stored(guard, value.clone()));
                        }
                        _ => {}
                    }
                }
                out
            }
            None if yes.ty == no.ty && matches!(yes.ty, Ty::Result(..)) => {
                let mut out = Self::atom(yes.ty.clone(), cond.ite(&yes.raw, &no.raw));
                out.local_bits = Self::selected_local_bits(cond, yes, no);
                match (&*yes.term, &*no.term) {
                    (Term::Failure, Term::Failure) => out.term = Rc::new(Term::Failure),
                    (Term::Wrapped(a), Term::Wrapped(b))
                        if matches!(a.ty, Ty::LocalOption(_)) && a.ty == b.ty =>
                    {
                        // Both branches are Ok, but only one may have
                        // constructed Some. Keep the nested pair until
                        // the SDK serializes it to a single word.
                        out.term = Rc::new(Term::Wrapped(Self::choose(cond, a, b)));
                    }
                    (Term::Failure, Term::Wrapped(v) | Term::Stored(_, v))
                    | (Term::Wrapped(v) | Term::Stored(_, v), Term::Failure) => {
                        // Only use this payload under the exact successful
                        // guard. Both error words and their order stay in raw.
                        out.term = Rc::new(Term::Stored(out.present(), v.clone()));
                    }
                    _ => {}
                }
                out
            }
            None if yes.ty == no.ty
                && matches!(
                    yes.ty,
                    // Early returns and ordinary branches both select
                    // entire tuples. Retain their children so a later
                    // field projection can follow just that field.
                    Ty::Tuple(_)
                        | Ty::Val
                        | Ty::Map(..)
                        | Ty::Vec(_)
                        | Ty::Bytes
                        | Ty::BytesN(_)
                        | Ty::BytesBuffer(_)
                        | Ty::Array(..)
                        | Ty::Slice(..)
                        | Ty::Boxed(_)
                        | Ty::Pinned(_)
                        | Ty::AnyBox(..)
                        | Ty::HeapVec(_)
                        | Ty::HeapDeque(_)
                        | Ty::HeapList(_)
                        | Ty::BinaryHeap(_)
                        | Ty::HeapMap(..)
                        | Ty::HeapSet(_)
                        | Ty::Text(_)
                        | Ty::OwnedText
                        | Ty::BoxedText
                        | Ty::CowText
                        | Ty::FromUtf8Error
                        | Ty::Utf8Chunk(_)
                        | Ty::Utf8Error
                        | Ty::SolStruct(_)
                        | Ty::SolBytes32
                        | Ty::SolUint256
                        | Ty::LocalOption(_)
                        | Ty::LocalResult(..)
                ) =>
            {
                Self {
                    ty: yes.ty.clone(),
                    raw: cond.ite(&yes.raw, &no.raw),
                    term: Rc::new(Term::Choice(cond.clone(), yes.clone(), no.clone())),
                    local_bits: Self::selected_local_bits(cond, yes, no),
                }
            }
            None => {
                let ty = if yes.ty == Ty::Void { &no.ty } else { &yes.ty };
                Self::atom(ty.clone(), cond.ite(&yes.raw, &no.raw))
            }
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
    prefix: usize,
    active: Bool,
    op: Op,
    args: Vec<Value>,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Body,
    Precondition,
    Case,
    Before,
    After,
}

// A local exit carries the locals that were live at that point. Later
// statements on the fallthrough path must not overwrite captured changes.
struct Departure {
    level: u32,
    when: Bool,
    value: Value,
    locals: Vec<Value>,
}

struct Frame {
    locals: Vec<Value>,
    live: Bool,
    returned: Vec<(Bool, Value)>,
    departures: Vec<Departure>,
}

// More than one application or condition may occupy the same source line.
// Keep identity through solving. Frame and trace constraints are collective.
#[derive(Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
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
    fold: Option<iteration::fold::Fold<'a>>,
    zip: Option<iteration::zip::Zip<'a>>,
    item: Option<&'a str>,
    key_case: Option<projection::KeyCase>,
    phase: Phase,
    independent_post: bool,
    token: bool,
    environment: BTreeSet<String>,
    linked: Option<linked::World<'a>>,
    args: Vec<Value>,
    result: Value,
    domain: Vec<Bool>,
    lookups: solve::Lookups,
    guards: Vec<Bool>,
    failures: Vec<outcomes::Failure>,
    witnesses: Vec<(String, Bool)>,
    success_cases: std::ops::Range<usize>,
    trial: Option<Vec<Bool>>,
    effects: Vec<Effect>,
    // Initial rows mentioned only by a law must survive case replay even
    // if the implementation omitted the corresponding lookup. Never add
    // a specification read to the executable footprint or effect trace.
    spec_reads: Vec<Effect>,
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

    fn new(
        program: &'a Program,
        m: &'a Method,
        item: Option<&'a str>,
        key_case: Option<projection::KeyCase>,
    ) -> Self {
        Self {
            program,
            method: m,
            fold: iteration::fold::recognize(program, m),
            zip: iteration::zip::recognize(program, m),
            item,
            key_case,
            phase: Phase::Body,
            independent_post: false,
            token: false,
            environment: BTreeSet::new(),
            linked: None,
            args: vec![],
            result: Value::void(),
            domain: vec![],
            lookups: solve::Lookups::default(),
            guards: vec![],
            failures: vec![],
            witnesses: vec![],
            success_cases: 0..0,
            trial: None,
            effects: vec![],
            spec_reads: vec![],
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
        }
    }

    fn evaluate(
        program: &'a Program,
        m: &'a Method,
        item: Option<&'a str>,
        key_case: Option<projection::KeyCase>,
    ) -> Res<Self> {
        let mut x = Self::new(program, m, item, key_case);
        if m.rules.is_empty() {
            return Err(format!("{} needs a specification. Add a postcondition or an explicit frame such as reads {{}}.",m.name));
        }
        for (name, t) in &program.defs.functions[&m.name].args {
            let mut v = x.input(t, Int::new_const(format!("arg_{name}")));
            if matches!(t, Ty::Error | Ty::InvokeError | Ty::ScError) {
                // The public adapter checks the low byte. Do not assume a
                // recognized discriminant or a particular code. In
                // particular, this premise does not apply to a speculative
                // downcast of an arbitrary Val inside the body.
                x.domain.push(v.raw.modulo(256).eq(3));
            }
            if *t == Ty::Val {
                let bits = x.fresh(&Ty::U64, "payload").raw;
                v.local_bits = Some(bits.clone());
                v.term = Rc::new(Term::Wire(bits));
            }
            x.args.push(v);
        }
        if let Some(index) = item {
            let v = x.input(&Ty::U32, Int::new_const(format!("arg_{index}")));
            x.args.push(v);
            if let Some(Traversal::Pairs { inner, .. }) = m.iteration.as_ref().map(|i| &i.kind) {
                let pos = x.input(&Ty::U32, Int::new_const(format!("arg_{inner}")));
                x.args.push(pos);
            }
        }
        let mut locals = x.args.clone();
        // Only the induction kernel re-enters a membership fold with a
        // free count. It is invisible to the ABI and the user's predicates.
        if m.iteration
            .as_ref()
            .is_some_and(|i| i.kind == Traversal::Membership)
        {
            locals.push(x.fresh(&Ty::U32, "membership_count"));
        }
        if let Some(Traversal::Policy {
            map: ty @ Ty::Map(key, value),
            slot: Some(i),
        }) = m.iteration.as_ref().map(|p| &p.kind)
        {
            let mut before = x.fresh(ty, "policy_previous");
            before.term = Rc::new(Term::Collection(
                "policy_input".into(),
                vec![],
                collections::len(&before),
            ));
            locals.push(before.clone());
            let (result, post) = x.invoke_frame(m, locals, boolean(true))?;
            x.result = result;
            let observed = x.fresh(key, "policy_key");
            let after = &post[*i as usize];
            let success = all(&[all(&x.guards), x.has_wire_tag(&x.result, &Ty::Error).not()]);
            x.policy_value(after, &observed, value, &success);
            x.args.extend([before, after.clone(), observed]);
        } else {
            x.result = x.invoke(m, locals, boolean(true))?;
        }
        x.result.require_live_value()?;
        // At a contract boundary Soroban rolls back a returned Error.
        // Local functions may inspect and recover from the very same value.
        let failure = x.has_wire_tag(&x.result, &Ty::Error);
        if failure.simplify().as_bool() != Some(false) {
            x.returned_error(&failure);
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
                holds: if self.phase == Phase::Case {
                    g
                } else if self.phase == Phase::Precondition {
                    all(&self.premises).implies(g)
                } else {
                    all(&self.guards).implies(g)
                },
            })
        }
    }

    fn track(&mut self, live: &Bool, op: &Op, args: &[Value]) {
        if self.phase == Phase::Body {
            if let Some(world) = &mut self.linked {
                world.record(self.guards.len(), live, op, args);
            }
            self.effects.push(Effect {
                prefix: self.guards.len(),
                active: live.clone(),
                op: op.clone().into_effect(),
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

// File names and headers identify the same obligation. A successful
// iteration does not establish the entry point or account policy.
fn obligation_name(m: &Method, item: bool) -> String {
    let suffix = if m.is_policy() {
        ".context"
    } else if item {
        ".item"
    } else {
        ""
    };
    format!("{}{suffix}", m.name)
}

pub(super) fn verify(
    mut program: Program,
    wasm: &[u8],
    specs: &[Contract],
    scope: crate::verifier::Scope<'_>,
    report: Option<crate::report::Report>,
    profile: Option<&str>,
    model_sha256: Option<&str>,
) -> crate::verifier::Result<Evidence> {
    use std::fs;
    backend::decode(&mut program, wasm)?;
    let hash = crate::verifier::digest(wasm);
    if let Some(r) = report {
        r.module(&hash, wasm.len())
    }
    let mut proofs = vec![];
    let mut evidence = Evidence::default();
    let plan = scope::plan(&program, scope.target())?;
    let mut units = iteration::units(&program, &plan.entries)?;
    for unit in &mut units {
        unit.laws()?;
    }
    for unit in &units {
        let m = &*unit.method;
        let mut x = Execution::run(&program, m, unit.item)?;
        x.check_invariants()?;
        if profile.is_some() {
            x.token_profile();
        }
        let record = matches!(scope, crate::verifier::Scope::Contract(Some(_)));
        let proof = x.prove(&hash, scope.target().is_some(), record)?;
        evidence.record(&x, unit);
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
        // A failed rerun must never leave a previous receipt next to
        // partially replaced evidence. A single-stage replay cannot
        // overwrite evidence of both stages either.
        if dir.join("receipt.json").try_exists()?
            || (model_sha256.is_some() && fs::read_dir(dir)?.next().is_some())
        {
            return Err("choose an empty directory for new proof evidence".into());
        }
        let mut queries = BTreeMap::new();
        for unit in &units {
            unit.save_induction(dir, &hash, &mut queries)?;
        }
        let mut cases = BTreeMap::new();
        for (m, proof, _, _, _, item) in &proofs {
            let unit = obligation_name(m, *item);
            let path = format!("{unit}.smt2");
            fs::write(dir.join(&path), &proof.query)?;
            queries.insert(path, crate::verifier::digest(proof.query.as_bytes()));
            for (i, case) in proof.cases.iter().enumerate() {
                fs::create_dir_all(dir.join("cases"))?;
                let path = format!("cases/{unit}.{i}.json");
                let data = serde_json::to_string_pretty(case)? + "\n";
                fs::write(dir.join(&path), &data)?;
                cases.insert(path, crate::verifier::digest(data.as_bytes()));
            }
        }
        let spec = serde_json::to_string_pretty(specs)? + "\n";
        fs::write(dir.join("spec.json"), &spec)?;
        // Build the index from discharged obligations, never by scanning
        // a directory which might contain queries from an older build.
        let index = serde_json::json!({
            "format":1, "wasm_sha256":hash, "model_sha256":model_sha256,
            "spec_sha256":crate::verifier::digest(spec.as_bytes()),
            "queries":queries, "cases":cases, "units":evidence.units, "profile":profile,
        });
        fs::write(
            dir.join("queries.json"),
            serde_json::to_string_pretty(&index)? + "\n",
        )?;
    }
    if let Some(r) = report {
        let mut iter = proofs.into_iter().peekable();
        while let Some((m, _, mut branches, mut ensures, partial, _)) = iter.next() {
            let mut items = vec![];
            while let Some((step, _, step_branches, step_ensures, _, _)) =
                iter.next_if(|proof| proof.5)
            {
                branches += step_branches;
                ensures += step_ensures;
                items.push(step);
            }
            r.typed(&m.name, branches, ensures, partial);
            diagnostic::conditions(m);
            for step in items {
                println!(
                    "    For each {}",
                    if step.is_policy() { "context" } else { "item" }
                );
                diagnostic::conditions(step);
            }
        }
    }
    Ok(evidence)
}
