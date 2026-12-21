//! Verification over a decoded module. A contract only supplies names, types
//! and obligations. All executable semantics come from the final Wasm bytes.
mod inline;
mod machine;
mod wasm;

pub(crate) use inline::verify_all;
pub use inline::{verify, verify_with_report};

#[derive(Clone, Copy)]
pub(crate) enum Scope<'a> {
    Contract(Option<&'a std::path::Path>),
    Function(&'a str),
}

impl<'a> Scope<'a> {
    pub(crate) fn target(self) -> Option<&'a str> {
        match self {
            Self::Function(name) => Some(name),
            Self::Contract(_) => None,
        }
    }
}
pub use machine::{canonical, pack, Outcome, Slot, Storage};
pub use wasm::{decode, Module};

use crate::manifest::validate_contracts;
pub use crate::manifest::Contract;
use sha2::{Digest, Sha256};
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

#[cfg(test)]
#[path = "../../tests/internal/machine.rs"]
mod machine_tests;
