//! Terminal output for compilation, verification and counterexamples.
use crate::spec::{Effects, Kind};
use crate::verifier::{Contract, Outcome, Slot};
use std::{
    env,
    ffi::OsStr,
    fmt::{Display, Write},
    io::{self, IsTerminal},
    path::Path,
};
use z3::{
    ast::{Bool, BV},
    Model,
};

// Decide separately for stdout and stderr: either one can be redirected.
fn color_enabled(terminal: bool) -> bool {
    if env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
        return false;
    }
    env::var_os("CLICOLOR_FORCE").is_some_and(|value| !value.is_empty() && value != "0")
        || terminal_color(terminal, env::var_os("TERM").as_deref())
}

fn terminal_color(terminal: bool, term: Option<&OsStr>) -> bool {
    terminal && term != Some(OsStr::new("dumb"))
}

#[cfg(test)]
#[path = "../tests/internal/report.rs"]
mod report_tests;

pub fn success(message: impl Display) {
    if color_enabled(io::stdout().is_terminal()) {
        println!("\x1b[1;32m{message}\x1b[0m");
    } else {
        println!("{message}");
    }
}

/// Keep local entry points and inlined helpers apart from calls whose
/// implementations live in other contracts. The graph is not an event trace.
pub fn calls(groups: &[crate::Callees]) {
    let mut local = Vec::new();
    let mut external = Vec::new();
    for group in groups {
        let mut names = group.entries.clone();
        names.extend(group.helpers.iter().map(|name| format!("{name} (helper)")));
        if !names.is_empty() {
            local.push(format!("    {} → {}", group.caller, names.join(", ")));
        }
        if !group.external.is_empty() {
            external.push(format!(
                "    {} → {}",
                group.caller,
                group.external.join(", ")
            ));
        }
    }
    if !local.is_empty() {
        println!("  Local calls\n{}\n", local.join("\n"));
    }
    if !external.is_empty() {
        println!(
            "  External calls (caller side only)\n{}\n",
            external.join("\n")
        );
    }
}

/// A successful aggregate query proves the conjunction. Print its source
/// clauses only after every selected method passed both verification stages.
pub(crate) fn condition(line: usize, text: impl Display) {
    let mark = if color_enabled(io::stdout().is_terminal()) {
        "\x1b[1;32m✓\x1b[0m"
    } else {
        "✓"
    };
    println!("    {mark} L{line:<3}  {text}");
}

pub fn skipped() {
    let message = "  ! Verification skipped (--unverified).";
    if color_enabled(io::stdout().is_terminal()) {
        println!("\x1b[1;33m{message}\x1b[0m");
    } else {
        println!("{message}");
    }
}

pub fn failure(error: impl Display, summary: &str) {
    if color_enabled(io::stderr().is_terminal()) {
        // Keep the source excerpt and counterexample in the default color.
        let text = error.to_string();
        let (headline, details) = text.split_at(text.find('\n').unwrap_or(text.len()));
        eprintln!("\x1b[1;31m{headline}\x1b[0m{details}\n\n\x1b[1;31m{summary}\x1b[0m");
    } else {
        eprintln!("{error}\n\n{summary}");
    }
}

#[derive(Clone, Copy, Default)]
pub struct Report {
    pub verbose: bool,
}

impl Report {
    pub(crate) fn typed(&self, name: &str, branches: usize, ensures: usize, restricted: bool) {
        success(format_args!("  ✓ {name:<20}  Verified"));
        if self.verbose {
            let scope = if restricted {
                "under preconditions"
            } else {
                "on successful calls"
            };
            let branches_label = if branches == 1 { "branch" } else { "branches" };
            let clauses = if ensures == 1 {
                "postcondition"
            } else {
                "postconditions"
            };
            println!("    Z3 UNSAT, {branches} {branches_label}, {ensures} {clauses} {scope}");
        }
    }
    pub(crate) fn function(&self, contract: &Contract, paths: usize, partial: bool) {
        let constructor = contract.name == "__constructor";
        let ensures = (!constructor).then(|| {
            contract
                .clauses
                .iter()
                .filter(|c| c.kind == Kind::Ensures)
                .count()
        });
        self.verified(&contract.name, paths, ensures, partial);
        if self.verbose {
            if constructor {
                println!("      Stores the supplied address in {}", contract.args[0]);
            } else {
                effects(&contract.effects);
            }
        }
    }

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
        success(format_args!("  ✓ {name:<20}  Verified{scope}"));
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

fn effects(effects: &Effects) {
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
    println!();
    success("All functions verified.");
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

    pub(crate) fn legend(&mut self) {
        self.reason("✗ violated here   · no verdict");
    }

    pub(crate) fn condition(&mut self, line: usize, text: String, violated: bool) {
        let mark = if violated { "✗" } else { "·" };
        self.reason(format!("{mark} L{line:<3}  {text}"));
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
        if self.reasons.is_empty() {
            text.push_str(
                "\n    No failing clause was found. The modeled paths may not cover this input.",
            );
        }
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
