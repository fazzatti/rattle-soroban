//! Only completed, lifted obligations enter this inventory. Each group has
//! one UNSAT query, a SAT query per requested case and any induction queries.
//! Writer discovery walks the actual effects, including inlined helpers.
use super::*;
use serde::Serialize;

#[derive(Default)]
pub(in crate::soroban) struct Evidence {
    pub(in crate::soroban) files: BTreeSet<String>,
    pub(in crate::soroban) units: BTreeMap<String, Unit>,
}

// Entries are in the same order as a violation's failed indexes.
// A group is one collective check. Never credit it to the last clause.
#[derive(Serialize)]
struct Claim {
    origin: Origin,
    violation: String,
}

#[derive(Serialize)]
pub(in crate::soroban) struct Unit {
    method: String,
    obligations: usize,
    claims: Vec<Claim>,
    induction: Vec<&'static str>,
    cases: Vec<String>,
    // Storage identities come from the decoded execution, including
    // branches. They describe possible sites, not charged network I/O.
    reads: BTreeSet<String>,
    writes: BTreeSet<String>,
    renews: BTreeSet<String>,
    invariants: usize,
}

impl Evidence {
    pub(super) fn record(&mut self, x: &Execution<'_>, step: &iteration::Unit<'_>) {
        let mut unit = Unit {
            method: x.method.name.clone(),
            obligations: x.obligations.len(),
            claims: x
                .obligations
                .iter()
                .map(|q| Claim {
                    origin: q.origin,
                    violation: q.label.clone(),
                })
                .collect(),
            induction: step.induction.iter().map(|(name, _)| *name).collect(),
            cases: x.witnesses.iter().map(|(case, _)| case.clone()).collect(),
            invariants: x.program.defs.invariants.len(),
            reads: BTreeSet::new(),
            writes: BTreeSet::new(),
            renews: BTreeSet::new(),
        };
        for effect in &x.effects {
            if let Op::Storage(slot, op) = &effect.op {
                let sites = if effect.op.category() == "reads" {
                    &mut unit.reads
                } else if op.starts_with("extend_ttl") {
                    &mut unit.renews
                } else {
                    &mut unit.writes
                };
                sites.insert(slot.clone());
            }
        }
        unit.cases.push("modeled success".into());
        let id = obligation_name(x.method, step.item.is_some());
        self.files.insert(format!("{id}.smt2"));
        for label in &unit.induction {
            self.files
                .insert(format!("induction/{}/{label}.smt2", unit.method));
        }
        for i in 0..unit.cases.len() {
            self.files.insert(format!("cases/{id}.{i}.json"));
        }
        self.units.insert(id, unit);
    }

    pub(in crate::soroban) fn summary(&self) {
        let obligations: usize = self
            .units
            .values()
            .map(|u| u.obligations + u.induction.len())
            .sum();
        let cases: usize = self.units.values().map(|u| u.cases.len()).sum();
        let writers = self
            .units
            .values()
            .filter(|u| !u.writes.is_empty() || !u.renews.is_empty())
            .map(|u| &u.method)
            .collect::<BTreeSet<_>>();
        let n = writers.len();
        println!("Checked scope · {obligations}/{obligations} lifted obligations · {cases}/{cases} modeled cases");
        if n > 0 {
            println!("  Storage writers and renewals · {n}/{n}");
        }
    }
}
