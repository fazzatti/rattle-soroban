//! Terminal output for compilation, verification and counterexamples.
use crate::spec::Effects;
use crate::verifier::{Outcome, Slot};
use std::{fmt::Write, path::Path};
use z3::{
    ast::{Bool, BV},
    Model,
};

pub(crate) fn parse_error(source: &str, err: syn::Error) -> String {
    let pos = err.span().start();
    let mut message = format!("Line {}, column {}   {err}", pos.line, pos.column + 1);
    if let Some(line) = source.lines().nth(pos.line.saturating_sub(1)) {
        let indent: String = line
            .chars()
            .take(pos.column)
            .map(|c| if c == '\t' { '\t' } else { ' ' })
            .collect();
        write!(message, "\n\n    {line}\n    {indent}^").unwrap();
    }
    message
}

#[derive(Clone, Copy, Default)]
pub struct Report {
    pub verbose: bool,
}

impl Report {
    pub fn module(&self, hash: &str, size: usize) {
        if self.verbose {
            println!(
                "  SHA-256  {hash}\n  Wasm     {size} bytes\n  Z3       {}\n",
                z3::full_version()
            );
        }
    }

    pub fn verified(&self, name: &str, paths: usize, ensures: Option<usize>, partial: bool) {
        let scope = if partial {
            " (success required only when preconditions hold)"
        } else {
            ""
        };
        println!("  ✓ {name:<20}  Verified{scope}");
        if self.verbose {
            let paths_label = if paths == 1 { "path" } else { "paths" };
            let clauses = match ensures {
                Some(1) => ", 1 postcondition".to_owned(),
                Some(n) => format!(", {n} postconditions"),
                None => String::new(),
            };
            let domain = if partial {
                "restricted inputs"
            } else {
                "all typed inputs"
            };
            println!("    Z3 UNSAT, {paths} symbolic {paths_label}{clauses}, {domain}");
        }
    }
}

pub(crate) fn effects(effects: &Effects) {
    if let Some(auth) = &effects.requires_auth {
        println!("      Requires authorization from {}", auth.value);
    }
    if let Some(reads) = &effects.reads {
        if reads.value.is_empty() {
            println!("      No storage reads");
        } else if effects.modifies.is_none() {
            println!("      Read-only access to {}", reads.value.join(", "));
        } else {
            println!("      May read {}", reads.value.join(", "));
        }
    }
    if let Some(writes) = &effects.modifies {
        if writes.value.is_empty() {
            println!("      No storage writes");
        } else {
            println!("      May modify {}", writes.value.join(", "));
        }
    }
    if let Some(event) = &effects.emits {
        let payload = if event.value.result {
            " with the returned value"
        } else {
            ""
        };
        println!("      Emits {} once{payload}", event.value.topic);
    }
}

pub fn complete(output: Option<&Path>) {
    println!("\nAll functions verified.");
    if let Some(dir) = output {
        println!("  Proofs   {}", dir.display());
    }
}

/// A concrete execution, decoded from the same model as the failed checks.
pub struct Counterexample<'a> {
    model: &'a Model,
    reasons: Vec<String>,
    rows: Vec<(String, String)>,
}

impl<'a> Counterexample<'a> {
    pub fn new(model: &'a Model) -> Self {
        Self {
            model,
            reasons: Vec::new(),
            rows: Vec::new(),
        }
    }

    pub fn holds(&self, condition: &Bool) -> bool {
        self.model.eval(condition, true).and_then(|b| b.as_bool()) == Some(true)
    }

    pub fn number(&self, value: &BV) -> Option<u64> {
        self.model.eval(value, true).and_then(|n| n.as_u64())
    }

    fn word(&self, value: &BV) -> String {
        match self.number(value) {
            Some(n) if n as u32 == 4 => (n >> 32).to_string(),
            Some(n) => format!("invalid u32 (0x{n:016x})"),
            None => "unknown".to_owned(),
        }
    }

    pub fn reason(&mut self, text: impl Into<String>) {
        self.reasons.push(text.into());
    }

    pub fn value(&mut self, label: impl Into<String>, value: impl ToString) {
        self.rows.push((label.into(), value.to_string()));
    }

    pub fn event(&mut self, topic: &str, data: &BV) {
        self.value(format!("Event {topic}"), self.word(data));
    }

    pub fn argument(&mut self, name: &str, word: &BV) {
        self.value(format!("Argument {name}"), self.word(word));
    }

    pub fn initial(&mut self, name: &str, slot: &Slot) {
        let value = if self.holds(&slot.present) {
            self.word(&slot.raw)
        } else {
            "0 (absent)".to_owned()
        };
        self.value(format!("Initial {name}"), value);
    }

    pub fn outcome<'k>(&mut self, state: &Outcome, keys: impl IntoIterator<Item = (&'k str, u64)>) {
        let result = state
            .result
            .as_ref()
            .map(|word| self.word(word))
            .unwrap_or_else(|| "trap".into());
        self.value("Actual result", result);
        let mut has_storage = false;
        for (name, code) in keys {
            has_storage = true;
            let slot = &state.slots[&code];
            let value = if self.holds(&slot.present) {
                self.word(&slot.raw)
            } else {
                "absent".into()
            };
            self.value(format!("Final {name}"), value);
        }
        if has_storage || !state.writes.is_empty() {
            self.value("Writes", state.writes.len());
        }
    }

    pub fn render(&self, name: &str) -> String {
        let mut text = format!("  ✗ {name:<20}  Verification failed\n");
        for reason in &self.reasons {
            write!(text, "\n    {reason}").unwrap();
        }
        if !self.rows.is_empty() {
            text.push_str("\n\n    Counterexample");
            let width = self
                .rows
                .iter()
                .map(|(label, _)| label.len())
                .max()
                .unwrap();
            for (label, value) in &self.rows {
                write!(text, "\n      {label:<width$}  {value}").unwrap();
            }
        }
        text
    }
}
