use super::*;
use z3::{Params, Solver};

#[derive(Debug)]
pub(super) struct Proof {
    pub query: String,
    pub cases: Vec<serde_json::Value>,
}

// Induction checks report errors through the compiler's source
// diagnostics. Preserve the solver's reason, including unknown/timeouts.
pub(super) fn explain(error: Box<dyn std::error::Error>) -> String {
    error.to_string()
}

pub(super) fn solver(domain: &[Bool], query: &Bool) -> crate::verifier::Result<Solver> {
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

pub(super) fn require_induction(label: &str, violation: &Bool) -> crate::verifier::Result<()> {
    if crate::verifier::satisfiable(&solver(&[], violation)?, label)? {
        return Err(format!("could not prove loop induction {label}").into());
    }
    Ok(())
}

// A violation can already be impossible from its path condition alone.
// In particular, post-state construction can otherwise pull unrelated
// bit vectors into an elementary proof about the input slice bounds.
// Only UNSAT is decisive here. SAT or unknown requires the full domain.
// This never substitutes for establishing a successful execution.
pub(super) fn impossible(query: &Bool) -> crate::verifier::Result<bool> {
    let standalone = solver(&[], query)?;
    let mut fast = Params::new();
    fast.set_u32("timeout", 75);
    standalone.set_params(&fast)?;
    Ok(standalone.check() == z3::SatResult::Unsat)
}

// Export the obligation that actually closes the proof. Attaching unrelated
// bit-vector and host equations to a contradiction changes the solver's
// search substantially. Dropping premises is sound only after the query
// without them has been proved impossible. The earlier reachability check
// always uses the original domain.
fn counterexample_check(
    domain: &[Bool],
    violations: &Bool,
) -> crate::verifier::Result<(Solver, bool)> {
    let stronger = domain.len() >= 16 && impossible(violations)?;
    let used = if stronger { &[][..] } else { domain };
    Ok((solver(used, violations)?, stronger))
}

// Each domain constraint may contain the same large expression for
// a branch or slice update. A single assertion lets SMT-LIB share its
// subexpressions with let bindings, instead of expanding the same term
// afresh in the output for each assertion. The solver above still sees
// exactly its original assertions in their original order.
pub(super) fn archive(
    assertions: &[Bool],
    hash: &str,
    label: &str,
    stronger: bool,
) -> crate::verifier::Result<String> {
    let one = Solver::new();
    one.assert(all(assertions));
    let text = one.to_smt2();
    // A serializer failure must not produce an empty proof artifact.
    let query = text
        .trim_end()
        .strip_suffix("(check-sat)")
        .ok_or("incomplete Z3 query")?;
    // Keep the binding header first and the one check-sat last. Readers
    // use both boundaries to detect incomplete or concatenated exports.
    let note = if stronger {
        "; Stronger obligation proved without domain assumptions.\n"
    } else {
        ""
    };
    Ok(format!(
        "; {label} counterexample, wasm sha256 {hash}\n{note}{query}(check-sat)\n"
    ))
}

// These dynamic reads have a deliberately conservative interpretation
// in universal proofs. For a success witness, however, each live read
// must also agree with the actual guest table in the *same* model.
struct Observation {
    table: Unicode,
    slot: u32,
    point: Int,
    value: Int,
    live: Bool,
}

#[derive(Default)]
pub(super) struct Lookups {
    kinds: BTreeSet<(Unicode, u32)>,
    reads: Vec<Observation>,
}

fn entry(table: Unicode, slot: u32, point: u32) -> (Int, Int) {
    let mut args = vec![Value::atom(Ty::U32, Int::from(point))];
    if matches!(table, Unicode::Upper | Unicode::Lower) {
        args.push(Value::atom(Ty::U32, Int::from(slot)));
    }
    let call = function(&format!("unicode_{table:?}"), &args);
    (call, Int::from(table.lookup(point, slot)))
}

impl Lookups {
    pub(super) fn observe(
        &mut self,
        table: Unicode,
        slot: u32,
        args: &[Value],
        live: &Bool,
    ) -> Int {
        self.kinds.insert((table, slot));
        let value = function(&format!("unicode_{table:?}"), args);
        self.reads.push(Observation {
            table,
            slot,
            point: args[0].raw.clone(),
            value: value.clone(),
            live: live.clone(),
        });
        value
    }

    fn mismatches(&self, model: &z3::Model) -> Option<BTreeSet<(Unicode, u32, u32)>> {
        let mut wrong = BTreeSet::new();
        let mut invalid = false;
        for read in &self.reads {
            if !model.eval(&read.live, true)?.as_bool()? {
                continue;
            }
            // An abstract case conversion can briefly select a surrogate
            // for the next read. Fix independent valid points first and
            // reject a witness which still contains an invalid scalar.
            let Some(p) = model
                .eval(&read.point, true)?
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .and_then(char::from_u32)
            else {
                invalid = true;
                continue;
            };
            let p = u32::from(p);
            let got = model.eval(&read.value, true)?.as_u64()?;
            if got != u64::from(read.table.lookup(p, read.slot)) {
                wrong.insert((read.table, read.slot, p));
            }
        }
        (!invalid || !wrong.is_empty()).then_some(wrong)
    }

    // None is the optional, already specialized fast probe. A mismatch
    // there only discards the sample. The full existential check adds
    // ground equations and refreshes all reads, since correcting a case
    // mapping can change the index or liveness of a subsequent lookup.
    fn confirm(
        &self,
        solver: &Solver,
        label: &str,
        limit: Option<usize>,
    ) -> crate::verifier::Result<bool> {
        let start = std::time::Instant::now();
        let mut passes = 0;
        loop {
            let sat = if limit.is_none() {
                solver.check() == z3::SatResult::Sat
            } else {
                crate::verifier::satisfiable(solver, label)?
            };
            if !sat || self.reads.is_empty() {
                return Ok(sat);
            }
            let model = solver
                .get_model()
                .ok_or("missing model for a successful execution")?;
            let wrong = self.mismatches(&model);
            if wrong.as_ref().is_some_and(BTreeSet::is_empty) {
                return Ok(true);
            }
            let Some(limit) = limit else { return Ok(false) };
            let ms = 30_000u128.saturating_sub(start.elapsed().as_millis());
            let Some(wrong) = wrong.filter(|_| passes < limit && ms > 0) else {
                return Err(format!("  ? {label:<20}  Verification inconclusive: could not confirm a Unicode table witness").into());
            };
            let mut params = Params::new();
            params.set_u32("timeout", ms as u32);
            solver.set_params(&params)?;
            for (table, slot, point) in wrong {
                let (value, actual) = entry(table, slot, point);
                solver.assert(value.eq(actual));
            }
            passes += 1;
        }
    }

    pub(super) fn reachable(&self, solver: &Solver, label: &str) -> crate::verifier::Result<bool> {
        self.confirm(solver, label, Some(64))
    }
}

// A tiny integer represented as four bytes supplies mostly NULs. Use the
// exact table entries for those bytes when trying a reachability witness.
// Retain the ground equalities: a symbolic application left in the query
// could become equal to a substituted one, so substitution alone could
// weaken the query. This strengthens only the existential candidate.
fn sample_lookups(candidate: Bool, lookups: &BTreeSet<(Unicode, u32)>, n: u32) -> Bool {
    if lookups.is_empty() {
        return candidate;
    }
    let mut pairs = Vec::new();
    for &(table, slot) in lookups {
        for point in [0, n] {
            pairs.push(entry(table, slot, point));
        }
    }
    let constants = pairs.iter().map(|(x, y)| (x, y)).collect::<Vec<_>>();
    let mut constraints = pairs.iter().map(|(x, y)| x.eq(y)).collect::<Vec<_>>();
    constraints.push(candidate.substitute(&constants).simplify());
    all(&constraints)
}

impl Execution<'_> {
    // An abstract predecessor can introduce successful paths that the
    // concrete loop never reaches. Require a real, separately executed
    // witness before either proof pass may use the fold invariant.
    pub(super) fn require_fold_witness(&self) -> crate::verifier::Result<()> {
        let reached = all(&[all(&self.premises), all(&self.guards)]);
        let label = &self.method.name;
        if !self
            .lookups
            .reachable(&solver(&self.domain, &reached)?, label)?
        {
            return Err(format!("{label}: no successful zero- or one-step fold witness").into());
        }
        Ok(())
    }

    fn record_case(
        &self,
        probe: &Solver,
        hash: &str,
        name: &str,
        case: &str,
        goal: &Bool,
    ) -> crate::verifier::Result<serde_json::Value> {
        let model = probe.get_model().unwrap();
        // The fast path may have substituted a concrete input. Replay
        // the original goal as well as that strengthened candidate.
        let mut assertions = probe.get_assertions();
        assertions.extend(self.domain.iter().cloned());
        assertions.push(goal.clone());
        let inputs = self.program.defs.functions[&self.method.name]
            .args
            .iter()
            .zip(&self.args)
            .map(|((id, _), v)| {
                let observed = model.eval(&v.raw, true).unwrap();
                assertions.push(v.raw.eq(&observed));
                (id.clone(), observed.to_string())
            })
            .collect::<BTreeMap<_, _>>();
        let smt =
            archive(&assertions, hash, name, false)?.replacen(" counterexample,", " witness,", 1);
        Ok(serde_json::json!({"label":case,"arguments":inputs,"expect":"sat","query":smt}))
    }

    pub(super) fn prove(
        &self,
        hash: &str,
        focused: bool,
        record: bool,
    ) -> crate::verifier::Result<Proof> {
        use crate::verifier::satisfiable;
        let label = &self.method.name;
        let reachable = all(&[all(&self.premises), all(&self.guards)]);
        // Reachability is existential. Try a cheap concrete witness before
        // asking the solver to find one through nonlinear arithmetic. A miss
        // or timeout falls back to the full query. No candidate constraint
        // enters the separate universal counterexample check below.
        // Substitute only fresh scalar argument constants. In
        // particular, never replace a length observation in a formula
        // independently of its collection. Keep those equalities in the
        // candidate. Simplifying here removes untaken conditional writes
        // before congruence solving.
        let sample = self
            .args
            .iter()
            .filter_map(|v| match &v.ty {
                Ty::Bytes | Ty::String | Ty::Symbol | Ty::Map(..) | Ty::Vec(_) => {
                    Some(collections::len(v).eq(0))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let integers = self
            .args
            .iter()
            .filter(|v| v.ty.integer().is_some())
            .map(|v| &v.raw)
            .collect::<Vec<_>>();
        let flags = self
            .args
            .iter()
            .filter(|v| v.ty == Ty::Bool)
            .map(|v| &v.raw)
            .collect::<Vec<_>>();
        let mut witness = None;
        // Vary small scalar inputs to exercise a boundary and the cases
        // on either side. Skip duplicate probes for collection-only calls.
        // Small integers have three zero bytes as u32. None can be a
        // four-character identifier. Try a printable word in either byte
        // order before asking the full solver for a successful execution.
        // A scalar classified as a digit or a letter can otherwise
        // require dozens of refinements of unrelated control codes.
        let text: &[u32] = if self.lookups.reads.is_empty() {
            &[]
        } else {
            &[48, 65, 97, 32, 223]
        };
        for n in [1, 3, 8, u32::from_be_bytes(*b"0000")]
            .into_iter()
            .chain(text.iter().copied())
        {
            if integers.is_empty() && flags.is_empty() && (sample.is_empty() || n != 1) {
                break;
            }
            let word = Int::from(n);
            let bit = Int::from(i32::from(n != 3));
            let constants = integers
                .iter()
                .map(|v| (*v, &word))
                .chain(flags.iter().map(|v| (*v, &bit)))
                .collect::<Vec<_>>();
            let candidate = all(&[all(&self.domain), reachable.clone(), all(&sample)])
                .substitute(&constants)
                .simplify();
            let candidate = sample_lookups(
                candidate,
                &self.lookups.kinds,
                u32::from(n.to_le_bytes()[0]),
            );
            let example = solver(&[], &candidate)?;
            // Read the original terms in the very same model. Without
            // these equations the substitutions above would leave their
            // input symbols unconstrained during the table check.
            if record || !self.lookups.reads.is_empty() {
                for (arg, word) in constants {
                    example.assert(arg.eq(word));
                }
            }
            let mut fast = Params::new();
            fast.set_u32("timeout", 100);
            example.set_params(&fast)?;
            if self.lookups.confirm(&example, label, None)? {
                witness = Some(example);
                break;
            }
        }
        let witness = match witness {
            Some(probe) => probe,
            None => {
                let probe = solver(&self.domain, &reachable)?;
                if !self.lookups.reachable(&probe, label)? {
                    return Err(format!(
                        "  ✗ {label:<20}  No successful execution satisfies the guards and preconditions"
                    ).into());
                }
                probe
            }
        };
        let violations = any(&self
            .obligations
            .iter()
            .map(|o| o.holds.not())
            .collect::<Vec<_>>());
        let (check, stronger) = counterexample_check(&self.domain, &violations)?;
        if !stronger && satisfiable(&check, label)? {
            return Err(self.counterexample(&check, focused, hash).into());
        }
        // A cover is existential. It can never be used as a premise for
        // a universal obligation, or be satisfied by a different witness.
        let name = obligation_name(self.method, self.item.is_some());
        let mut cases = vec![];
        for (case, condition) in &self.witnesses {
            let probe = solver(&self.domain, condition)?;
            if !self.lookups.reachable(&probe, label)? {
                return Err(format!("{label}: unreachable verification case: {case}").into());
            }
            if record {
                cases.push(self.record_case(&probe, hash, &name, case, condition)?);
            }
        }
        if record {
            cases.push(self.record_case(&witness, hash, &name, "modeled success", &reachable)?);
        }
        let query = if record {
            archive(&check.get_assertions(), hash, &name, stronger)?
        } else {
            String::new()
        };
        Ok(Proof { query, cases })
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/solve.rs"]
mod tests;
