use super::*;
use z3::{Params, Solver};

fn solver(domain: &[Bool], query: &Bool) -> crate::verifier::Result<Solver> {
    let mut p = Params::new();
    p.set_u32("timeout", 30_000);
    let solver = Solver::new();
    solver.set_params(&p)?;
    for condition in domain {
        solver.assert(condition)
    }
    solver.assert(query);
    Ok(solver)
}

impl Execution<'_> {
    pub(super) fn prove(&self, hash: &str, focused: bool) -> crate::verifier::Result<String> {
        use crate::verifier::satisfiable;
        let label = &self.method.name;
        let reachable = all(&[all(&self.premises), all(&self.guards)]);
        // Reachability is existential. Try a cheap concrete witness before
        // asking the solver to find one through nonlinear arithmetic. A miss
        // or timeout falls back to the full query. No candidate constraint
        // enters the separate universal counterexample check below.
        let sample = self
            .args
            .iter()
            .filter(|v| v.ty.integer().is_some())
            .map(|v| v.raw.eq(1))
            .collect::<Vec<_>>();
        let witness = if sample.is_empty() {
            false
        } else {
            let example = solver(&self.domain, &reachable)?;
            let mut fast = Params::new();
            fast.set_u32("timeout", 100);
            example.set_params(&fast)?;
            example.assert(all(&sample));
            example.check() == z3::SatResult::Sat
        };
        if !witness && !satisfiable(&solver(&self.domain, &reachable)?, label)? {
            return Err(format!(
                "  ✗ {label:<20}  No successful execution satisfies the guards and preconditions"
            )
            .into());
        }
        let violations = any(&self
            .obligations
            .iter()
            .map(|o| o.holds.not())
            .collect::<Vec<_>>());
        let check = solver(&self.domain, &violations)?;
        let query = format!("; {label} counterexample, wasm sha256 {hash}\n{check}\n(check-sat)\n");
        if satisfiable(&check, label)? {
            return Err(self.counterexample(&check, focused).into());
        }
        Ok(query)
    }
}
