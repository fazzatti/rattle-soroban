//! Validation shared by source checking and replay of numeric contracts.
use crate::spec::{Clause, Effects, Kind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The direct Soroban backend's resource objective. Replay uses the same
/// deterministic plan as the build and checks the complete emitted module.
#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum OptimizationGoal {
    /// Minimize recurring host dispatch and instantiation costs.
    #[default]
    Cpu,
    /// Prefer avoiding a guest page for eligible storage getters.
    Memory,
}

impl OptimizationGoal {
    fn is_default(&self) -> bool {
        *self == Self::Cpu
    }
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
    #[serde(default, skip_serializing_if = "OptimizationGoal::is_default")]
    pub(crate) optimization: OptimizationGoal,
}

fn identifier(name: &str, limit: usize) -> bool {
    matches!(
        name.as_bytes().first(),
        Some(b'a'..=b'z' | b'A'..=b'Z' | b'_')
    ) && name.len() <= limit
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(crate) fn validate_contracts(
    contracts: &[Contract],
    target: Option<&str>,
) -> std::result::Result<(), String> {
    for contract in contracts {
        contract.validate(target.is_none_or(|name| name == contract.name))?;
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
    fn validate(&self, require_claim: bool) -> std::result::Result<(), String> {
        if !self.optimization.is_default() {
            return Err("resource optimization requires a typed Soroban specification".into());
        }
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
        if require_claim && !self.clauses.iter().any(|c| c.kind == Kind::Ensures) {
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
