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
    pub(super) fn counterexample(&self, solver: &Solver, focused: bool, hash: &str) -> Violation {
        let original = solver.get_model().unwrap();
        // A failed property is easier to interpret on the author's own
        // example. Only refine a known SAT violation. A miss or timeout
        // cannot change its status or replace the original counterexample.
        for (_, condition) in self.witnesses[self.success_cases.clone()]
            .iter()
            .rev()
            .take(3)
        {
            let mut short = z3::Params::new();
            short.set_u32("timeout", 250);
            solver.set_params(&short).unwrap();
            if solver.check_assumptions(std::slice::from_ref(condition)) == SatResult::Sat {
                return self.violation(&solver.get_model().unwrap(), focused, hash);
            }
        }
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
            return self.violation(&original, focused, hash);
        }
        if solver.check_assumptions(&empty) == SatResult::Sat
            || empty.len() > 1 && solver.check_assumptions(&[reachable]) == SatResult::Sat
        {
            return self.violation(&solver.get_model().unwrap(), focused, hash);
        }
        self.violation(&original, focused, hash)
    }

    fn details(&self, model: &Model, v: &Value) -> String {
        if let Some(x) = display(model, &v.ty, &v.raw) {
            return x;
        }
        let words = self
            .parts(v)
            .into_iter()
            .filter_map(|(id, t, word)| display(model, &t, &word).map(|n| format!("{id} = {n}")))
            .collect::<Vec<_>>();
        if words.is_empty() {
            format!("{:?} #{}", v.ty, model.eval(&v.raw, true).unwrap())
        } else {
            words.join(", ")
        }
    }

    fn context(&self, model: &Model, out: &mut Counterexample<'_>) {
        for (name, title) in [
            ("get_ledger_sequence", "Ledger"),
            ("get_ledger_timestamp", "Timestamp"),
            ("get_max_live_until_ledger", "Maximum live ledger"),
        ] {
            if !self.environment.contains(name) {
                continue;
            }
            let word = Int::new_const(name);
            if let Some(value) = model.eval(&word, false).and_then(|v| v.as_u64()) {
                out.value(title, value);
            }
        }
        let mut replies = self.responses.iter();
        for effect in &self.effects {
            if let Op::External(c) = &effect.op {
                let reply = replies.next().unwrap();
                if out.holds(&effect.active) && out.holds(&all(&self.guards[..effect.prefix])) {
                    let id = c.method.as_deref().unwrap_or("dynamic call");
                    out.value(
                        format!("Symbolic reply to {id}"),
                        self.details(model, reply),
                    );
                }
            }
        }
    }

    pub(super) fn describe(&self, model: &Model, focused: bool) -> String {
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
            .filter(|e| out.holds(&e.active) && out.holds(&all(&self.guards[..e.prefix])))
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

        self.context(model, &mut out);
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
        let observed = self
            .spec_reads
            .iter()
            .filter(|e| out.holds(&e.active))
            .collect::<Vec<_>>();
        for e in active.into_iter().chain(observed) {
            match &e.op {
                Op::Storage(key, op) => {
                    let slot = &defs.storage[key];
                    if matches!(op.as_str(), "set" | "remove") {
                        writes += 1;
                    }
                    let keys = &e.args[..slot.keys.len()];
                    let mut label = self.storage_label(key).to_owned();
                    if !keys.is_empty() {
                        let names = keys
                            .iter()
                            .map(|k| self.details(model, k))
                            .collect::<Vec<_>>()
                            .join(", ");
                        label = format!("{label}[{names}]");
                        if seen.insert(label.clone()) {
                            let present = function(&format!("has_{key}"), keys).eq(1);
                            let initial = if out.holds(&present) {
                                self.details(
                                    model,
                                    &Value::atom(
                                        slot.value.clone(),
                                        function(&format!("initial_{key}"), keys),
                                    ),
                                )
                            } else {
                                "absent".into()
                            };
                            out.value(format!("Initial {label}"), initial);
                        }
                        if op == "set" {
                            let value = self.details(model, &e.args[keys.len()]);
                            final_values.insert(label, Some(value));
                        } else if op == "remove" {
                            final_values.insert(label, Some("absent".into()));
                        }
                        continue;
                    }
                    let first = seen.insert(label.clone());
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
                // A generated guarded equality uses a short-circuit
                // disjunction. When it fails, its right side was reached.
                // A direct result equality already has the dedicated
                // expected and actual result rows below.
                if rule.applied.is_some()
                    && !matches!(rule.condition.first(), Some(Step::Result))
                    && !out.holds(&claim.test())
                {
                    let equality = match &*claim.term {
                        Term::Binary(op, _, right) if op == "||" => right,
                        _ => claim,
                    };
                    if let Term::Binary(op, actual, expected) = &*equality.term {
                        if op == "==" {
                            out.value("Equality left side", self.details(model, actual));
                            out.value("Equality right side", self.details(model, expected));
                        }
                    }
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
            let code = self
                .failures
                .iter()
                .find(|f| out.holds(&f.active) && out.holds(&all(&self.guards[..f.prefix])))
                .and_then(|f| model.eval(&f.word, true)?.as_u64())
                .filter(|word| *word as u32 == 3);
            if let Some(code) = code {
                out.value("Actual result", format!("contract error {}", code >> 32));
            } else {
                out.value("Actual result", "trap")
            }
            if writes > 0 {
                out.value("Attempted writes before rollback", writes);
            }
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
