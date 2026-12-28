//! Render one concrete counterexample for both SDK and shorthand contracts.
//! Preferences apply only after the full violation query is satisfiable.
use super::*;
use crate::report::Counterexample;
use z3::{Model, SatResult, Solver};

fn condition_text(rule: &Rule) -> String {
    if rule.text.is_empty() {
        format!("{} {{}}", rule.kind)
    } else if !rule.text.contains('\n') && rule.kind.len() + rule.text.len() <= 83 {
        format!("{} {{ {} }}", rule.kind, rule.text)
    } else {
        block(&rule.kind, &rule.text, rule.line)
    }
}

// Use token boundaries so commas and whitespace inside strings survive.
// Keep one checkmark for the clause even when several calls share it.
fn block(kind: &str, text: &str, line: usize) -> String {
    use rustc_lexer::TokenKind::*;
    let margin = " ".repeat(9 + line.to_string().len().max(3));
    let mut result = format!("{kind} {{\n{margin}    ");
    let mut remaining = text;
    let mut depth = 0usize;
    let mut separate = false;
    let mut opens_block = false;
    let mut width = 0;
    for token in rustc_lexer::tokenize(text) {
        let (part, rest) = remaining.split_at(token.len);
        remaining = rest;
        match token.kind {
            OpenParen | OpenBracket | OpenBrace => depth += 1,
            CloseParen | CloseBracket | CloseBrace => depth = depth.saturating_sub(1),
            Whitespace
                if separate
                    || part.contains('\n')
                    || width > 82
                    || (depth == 1 && (opens_block || rest.starts_with('}'))) =>
            {
                result.push('\n');
                result.push_str(&margin);
                result.push_str("    ");
                if !separate && !rest.starts_with('}') {
                    result.push_str("    ");
                }
                width = 0;
                separate = false;
                opens_block = false;
                continue;
            }
            _ => {}
        }
        opens_block = token.kind == OpenBrace;
        separate = token.kind == Comma && depth == 0;
        result.push_str(part);
        width += part.len();
    }
    format!("{result}\n{margin}}}")
}

pub(super) fn conditions(method: &Method) {
    let mut last = None;
    for rule in &method.rules {
        if rule.applied.as_ref() != last {
            last = rule.applied.as_ref();
            if let Some(site) = last {
                println!("    {site}");
            }
        }
        crate::report::condition(rule.line, condition_text(rule));
    }
}

/// A single counterexample can refute several claims. It cannot prove the
/// others. Do not single out one member of a conjunction or an ordered trace.
fn failed_conditions(out: &mut Counterexample<'_>, method: &Method, failures: &[&Obligation]) {
    out.legend();
    let mut last = None;
    let mut needs_detail = true;
    for (i, rule) in method.rules.iter().enumerate() {
        if rule.applied.as_ref() != last {
            last = rule.applied.as_ref();
            if let Some(site) = last {
                out.reason(site);
            }
        }
        let violated = failures.iter().any(|q| match q.origin {
            Origin::Rule(index) => index == i,
            Origin::Group(kind) => {
                kind == rule.kind && method.rules.iter().filter(|r| r.kind == kind).count() == 1
            }
        });
        out.condition(rule.line, condition_text(rule), violated);
        if violated && failures[0].label == effects::label(rule) {
            needs_detail = false;
        }
    }
    if needs_detail {
        out.reason(&failures[0].label);
    }
}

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
    pub(super) fn counterexample(&self, solver: &Solver, focused: bool) -> String {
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
        // A concrete violation may already have every preferred property.
        // Rechecking it with assumptions can force an expensive switch to
        // incremental solving on a problem we have just finished.
        if Counterexample::new(&original).holds(&all(&empty)) {
            return self.describe(&original, focused);
        }
        if solver.check_assumptions(&empty) == SatResult::Sat
            || empty.len() > 1 && solver.check_assumptions(&[reachable]) == SatResult::Sat
        {
            return self.describe(&solver.get_model().unwrap(), focused);
        }
        self.describe(&original, focused)
    }

    fn describe(&self, model: &Model, focused: bool) -> String {
        let name = &self.method.name;
        let defs = &self.program.defs;
        let mut out = Counterexample::new(model);
        let failures = self
            .obligations
            .iter()
            .filter(|q| !out.holds(&q.holds))
            .collect::<Vec<_>>();
        let failed = failures[0];
        if focused {
            failed_conditions(&mut out, self.method, &failures);
        } else {
            // A failed projection or bounds check can precede the final
            // formula. The ordinary report has no clause table, so show
            // the rule whose expression failed as well as the reason.
            if let (Origin::Rule(i), "undefined specification expression") =
                (failed.origin, failed.label.as_str())
            {
                out.reason(effects::label(&self.method.rules[i]));
            }
            out.reason(&failed.label);
        }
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
            let base = defs.functions[name].args.len();
            let v = &self.args[base];
            out.value(
                format!("Iteration {index}"),
                display(model, &v.ty, &v.raw).unwrap(),
            );
            if let Some(Traversal::Pairs { inner, .. }) =
                self.method.iteration.as_ref().map(|i| &i.kind)
            {
                let v = &self.args[base + 1];
                out.value(
                    format!("Candidate {inner}"),
                    display(model, &v.ty, &v.raw).unwrap(),
                );
            }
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
            for ((i, rule), claim) in self
                .method
                .rules
                .iter()
                .enumerate()
                .filter(|(_, r)| r.kind == "ensures")
                .zip(&self.claims)
            {
                if failed.origin != Origin::Rule(i) {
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
