//! Verification over a decoded module. A contract only supplies names, types
//! and obligations. All executable semantics come from the final Wasm bytes.
mod inline;
mod machine;
mod wasm;

pub use inline::{verify, verify_with_report};
pub use machine::{canonical, pack, Outcome, Slot, Storage};
pub use wasm::{decode, Module};

use crate::spec::{Clause, Effects, Kind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use z3::{ast::Bool, Params, SatResult, Solver};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn require(condition: bool, message: impl Into<String>) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(message.into().into())
    }
}

pub fn digest(wasm: &[u8]) -> String {
    format!("{:x}", Sha256::digest(wasm))
}

/// The negation of total path coverage and compliance on every feasible path.
/// All inputs remain free in this quantifier-free bit-vector query.
pub fn counterexample(paths: &[Outcome], property: impl Fn(&Outcome) -> Bool) -> Bool {
    let covered = Bool::or(&paths.iter().map(|s| &s.path).collect::<Vec<_>>());
    let mut violations = vec![covered.not()];
    violations.extend(
        paths
            .iter()
            .map(|s| Bool::and(&[&s.path, &property(s).not()])),
    );
    Bool::or(&violations)
}

pub fn solver_for(formula: &Bool) -> Result<Solver> {
    let solver = Solver::new_for_logic("QF_BV").ok_or("Z3 does not support QF_BV")?;
    let mut params = Params::new();
    params.set_u32("timeout", 30_000);
    solver.set_params(&params)?;
    solver.assert(formula);
    Ok(solver)
}

/// Keep unknown and timeout distinct from an unsatisfiable violation query.
pub fn satisfiable(solver: &Solver, label: &str) -> Result<bool> {
    match solver.check() {
        SatResult::Sat => Ok(true),
        SatResult::Unsat => Ok(false),
        SatResult::Unknown => Err(format!(
            "  ? {label:<20}  Verification inconclusive\n\n    Could not finish the proof ({}).",
            solver
                .get_reason_unknown()
                .as_deref()
                .unwrap_or("no reason provided")
        )
        .into()),
    }
}

pub fn smt_query(solver: &Solver, name: &str, hash: &str) -> String {
    format!(
        "; {name} counterexample, wasm sha256 {hash}\n(set-logic QF_BV)\n{solver}\n(check-sat)\n"
    )
}

/// The serializable specification of one exported function.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub(crate) name: String,
    pub(crate) args: Vec<String>,
    pub(crate) keys: Vec<String>,
    pub(crate) clauses: Vec<Clause>,
    #[serde(default, skip_serializing_if = "Effects::is_empty")]
    pub(crate) effects: Effects,
    /// Canonical typed modules include their source for reproducible
    /// translation validation. The v1 format remains replayable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) typed: Option<String>,
}

fn identifier(name: &str, limit: usize) -> bool {
    matches!(
        name.as_bytes().first(),
        Some(b'a'..=b'z' | b'A'..=b'Z' | b'_')
    ) && name.len() <= limit
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(crate) fn validate_contracts(contracts: &[Contract]) -> std::result::Result<(), String> {
    for contract in contracts {
        contract.validate()?;
    }
    let owner = contracts
        .iter()
        .find(|c| c.name == "__constructor")
        .map(|c| &c.args[0]);
    for c in contracts {
        if owner.is_some_and(|key| c.keys.contains(key)) {
            return Err(format!(
                "{}: the constructor address is reserved for authorization",
                c.name
            ));
        }
        if let Some(auth) = &c.effects.requires_auth {
            if Some(&auth.value) != owner || c.args.contains(&auth.value) {
                return Err(format!(
                    "{}: line {}: requires_auth must name the stored constructor address",
                    c.name, auth.line
                ));
            }
        }
    }
    Ok(())
}

impl Contract {
    /// Apply the same rules to compiler declarations and to saved manifests.
    pub(crate) fn validate(&self) -> std::result::Result<(), String> {
        if self.name == "__constructor" {
            if self.args.len() != 1
                || !identifier(&self.args[0], 9)
                || matches!(self.args[0].as_str(), "old" | "result")
                || !self.keys.is_empty()
                || !self.clauses.is_empty()
                || !self.effects.is_empty()
            {
                return Err("invalid address constructor".into());
            }
            return Ok(());
        }
        if !identifier(&self.name, 32) || self.name.starts_with("__") || self.name == "memory" {
            return Err("invalid export name".to_string());
        }
        if self.args.len() > 32 || self.args.iter().any(|a| !identifier(a, 30)) {
            return Err(format!("{}: invalid arguments", self.name));
        }
        let mut declared = BTreeSet::from(["result", "old"]);
        for name in self.args.iter().chain(&self.keys) {
            if !declared.insert(name.as_str()) {
                return Err(format!("{}: ambiguous name '{name}'", self.name));
            }
        }
        for key in &self.keys {
            if key.is_empty()
                || key.len() > 9
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err(format!("{}: invalid storage key", self.name));
            }
        }
        for (kind, clause) in [
            ("reads", &self.effects.reads),
            ("modifies", &self.effects.modifies),
        ] {
            let Some(clause) = clause else { continue };
            let mut names = BTreeSet::new();
            for key in &clause.value {
                let owner_read = kind == "reads"
                    && self
                        .effects
                        .requires_auth
                        .as_ref()
                        .is_some_and(|auth| auth.value == *key);
                if !(self.keys.contains(key) || owner_read) || !names.insert(key) {
                    return Err(format!(
                        "{}: line {}: unknown or duplicate {kind} key '{key}'",
                        self.name, clause.line
                    ));
                }
            }
        }
        if let Some(event) = &self.effects.emits {
            if !identifier(&event.value.topic, 9) {
                return Err(format!(
                    "{}: line {}: emits needs a short event symbol (1-9 characters)",
                    self.name, event.line
                ));
            }
        }
        if !self.clauses.iter().any(|c| c.kind == Kind::Ensures) {
            return Err(format!("{}: missing ensures clause", self.name));
        }
        for clause in &self.clauses {
            clause
                .check_names(&self.args, &self.keys)
                .map_err(|e| format!("{}: {e}", self.name))?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/internal/machine.rs"]
mod machine_tests;
