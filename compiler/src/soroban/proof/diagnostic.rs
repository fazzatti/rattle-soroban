//! Render one concrete counterexample for both SDK and shorthand contracts.
//! Preferences apply only after the full violation query is satisfiable.
use super::*;
use crate::report::Counterexample;
use z3::{Model, SatResult, Solver};

fn display(model: &Model, ty: &Ty, raw: &Int) -> Option<String> {
    let v = model.eval(raw, true).unwrap();
    match ty {
        Ty::Bool => Some((v.as_i64() == Some(1)).to_string()),
        Ty::Address | Ty::MuxedAddress => Some(format!("address #{v}")),
        _ if ty.integer().is_some() => Some(v.to_string()),
        _ => None,
    }
}

impl Execution<'_> {
    // Prefer a successful call on empty storage to an unrelated boundary
    // trap. If no such witness exists use a successful call, then the
    // original model (a precondition may promise an impossible success).
    pub(super) fn counterexample(&self, solver: &Solver) -> String {
        let original = solver.get_model().unwrap();
        let reachable = all(&[all(&self.guards), all(&self.premises)]);
        let mut empty = vec![reachable.clone()];
        for e in &self.effects {
            if let Op::Storage(key, op) = &e.op {
                if op == "get_or" || op == "lookup" {
                    let n = self.program.defs.storage[key].keys.len();
                    empty.push(function(&format!("has_{key}"), &e.args[..n]).eq(0));
                }
            }
        }
        if solver.check_assumptions(&empty) == SatResult::Sat
            || empty.len() > 1 && solver.check_assumptions(&[reachable]) == SatResult::Sat
        {
            return self.describe(&solver.get_model().unwrap());
        }
        self.describe(&original)
    }

    fn describe(&self, model: &Model) -> String {
        let name = &self.method.name;
        let defs = &self.program.defs;
        let mut out = Counterexample::new(model);
        let failed = self
            .obligations
            .iter()
            .find(|q| !out.holds(&q.holds))
            .unwrap();
        out.reason(&failed.label);
        let active = self
            .effects
            .iter()
            .filter(|e| out.holds(&e.active))
            .collect::<Vec<_>>();
        let auth = active
            .iter()
            .filter(|e| e.op.category() == "requires_auth")
            .count();
        if failed.label.contains("requires_auth") && auth == 0 {
            out.reason("Call require_auth() on the expected address before any write, event or external call.");
        }

        for ((id, _), v) in defs.functions[name].args.iter().zip(&self.args) {
            if let Some(text) = display(model, &v.ty, &v.raw) {
                out.value(format!("Argument {id}"), text);
            }
        }

        if let Some(index) = self.item {
            let v = self.args.last().unwrap();
            out.value(
                format!("Iteration {index}"),
                display(model, &v.ty, &v.raw).unwrap(),
            );
        }
        let mut seen = BTreeSet::new();
        let mut writes = 0;
        let mut final_values = BTreeMap::new();
        let mut events = vec![];
        for e in active {
            match &e.op {
                Op::Storage(key, op) => {
                    let slot = &defs.storage[key];
                    if matches!(op.as_str(), "set" | "remove") {
                        writes += 1;
                    }
                    // Do not merge entries of an indexed family in a single
                    // row. The exact affected key is in the frame diagnostic.
                    if !slot.keys.is_empty() {
                        continue;
                    }
                    let label = self.storage_label(key);
                    let first = seen.insert(key);
                    match op.as_str() {
                        "set" => {
                            let value = &e.args[0];
                            final_values.insert(label, display(model, &value.ty, &value.raw));
                        }
                        "remove" => {
                            final_values.insert(label, Some("absent".to_owned()));
                        }
                        _ if first && e.op.category() == "reads" => {
                            let text = if out.holds(&function(&format!("has_{key}"), &[]).eq(1)) {
                                display(
                                    model,
                                    &slot.value,
                                    &function(&format!("initial_{key}"), &[]),
                                )
                            } else if op == "get_or" {
                                display(model, &slot.value, &e.args[0].raw)
                                    .map(|v| format!("{v} (absent)"))
                            } else {
                                Some("absent".to_owned())
                            };
                            if let Some(v) = text {
                                out.value(format!("Initial {label}"), v)
                            }
                        }
                        _ => {}
                    }
                }
                Op::Event(id) => {
                    if let [v] = &*e.args {
                        if let Some(text) = display(model, &v.ty, &v.raw) {
                            events.push((id, text))
                        }
                    }
                }
                _ => {}
            }
        }
        if out.holds(&all(&self.guards)) {
            for (rule, claim) in self
                .method
                .rules
                .iter()
                .filter(|r| r.kind == "ensures")
                .zip(&self.claims)
            {
                if !failed
                    .label
                    .starts_with(&format!("Line {}   ensures", rule.line))
                {
                    continue;
                }
                if let Term::Binary(op, a, b) = claim.term.as_ref() {
                    if op == "=="
                        && matches!(rule.condition.first(), Some(Step::Result))
                        && a.raw == self.result.raw
                    {
                        if let Some(expected) = display(model, &b.ty, &b.raw) {
                            out.value("Expected result", expected)
                        }
                    }
                }
            }
            if let Some(value) = display(model, &self.result.ty, &self.result.raw) {
                out.value("Actual result", value)
            }
            for (key, value) in final_values {
                if let Some(text) = value {
                    out.value(format!("Final {key}"), text)
                }
            }
            if writes > 0 {
                out.value("Writes", writes)
            }
            if failed.label.contains("requires_auth") {
                out.value("Auth calls", auth)
            }
            for (id, text) in events {
                out.value(format!("Event {id}"), text)
            }
        } else {
            out.value("Actual result", "trap")
        }
        out.render(name)
    }

    pub(super) fn storage_label<'a>(&'a self, key: &'a str) -> &'a str {
        let slots = &self.program.defs.storage;
        if let KeyLayout::Symbol(name) = &slots[key].layout {
            if slots
                .values()
                .filter(
                    |s| matches!(&s.layout,KeyLayout::Symbol(n)|KeyLayout::Tagged(n) if n==name),
                )
                .count()
                == 1
            {
                return name;
            }
        }
        key
    }
}
