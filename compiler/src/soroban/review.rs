//! Reproducible inventories for human review and CI. A receipt describes
//! a completed build. Its contents never enter the solver as assumptions.
mod compare;
pub(super) mod profile;
#[cfg(test)]
#[path = "../../tests/internal/review.rs"]
mod tests;
pub use super::proof::{linked, Violation};

use super::*;
use crate::verifier::{digest, Result as Check};
use serde::Serialize;
use std::fs;
use std::path::Path;

const PROVER_REVISION: &str = "3237c1496bb7566637d2bacf51c67d8c984d4e56";

#[derive(Serialize)]
struct Property {
    id: String,
    line: usize,
    kind: String,
    statement: String,
    applied: Option<String>,
    expands: Vec<String>,
    evidence: &'static str,
    lemmas: Vec<&'static str>,
}

#[derive(Serialize)]
struct Entry {
    function: String,
    stage: String,
    signature: String,
    reads: &'static str,
    success: &'static str,
    calls: usize,
    replies: Vec<Option<String>>,
    authority: Vec<String>,
    permissions: Vec<String>,
    properties: Vec<Property>,
}

#[derive(Serialize)]
struct Inventory {
    format: u32,
    compiler: &'static str,
    source_prover: &'static str,
    sdk: &'static str,
    host_model: &'static str,
    solver: String,
    solver_timeout_ms: u32,
    protocol: u32,
    profile: Option<String>,
    assumptions: Vec<&'static str>,
    optimization: crate::OptimizationGoal,
    schema_sha256: String,
    abi_sha256: String,
    source_sha256: String,
    wasm_sha256: String,
    model_sha256: String,
    entries: Vec<Entry>,
    dependencies: BTreeMap<String, Vec<crate::Callees>>,
    invariants: Vec<Property>,
}

/// Checked declarations and bindings. Produced before the source prover runs
/// so a comparison never overwrites the baseline it is about to inspect.
pub struct Review {
    inventory: Inventory,
    target: Option<String>,
    changes: Vec<String>,
    previous_model: Option<String>,
}

fn fingerprint(value: impl std::fmt::Debug) -> String {
    digest(format!("{value:?}").as_bytes())
}

fn statements(rules: &[Rule], kinds: &[&str]) -> Vec<String> {
    rules
        .iter()
        .filter(|r| kinds.contains(&r.kind.as_str()))
        .map(|r| format!("{} {{ {} }}", r.kind, r.text))
        .collect()
}

fn entry(program: &Program, m: &Method, stage: String, rules: &[Rule]) -> Entry {
    let sig = &program.defs.functions[&m.name];
    let mut occurrences = BTreeMap::new();
    let properties = rules
        .iter()
        .map(|r| {
            // A reply label is authoring metadata. Its resolved slot is
            // already part of the typed expression.
            let trace = r
                .effects
                .iter()
                .map(|e| (&e.when, &e.op, &e.args))
                .collect::<Vec<_>>();
            let key = fingerprint((
                &m.name,
                &stage,
                &r.kind,
                &r.condition,
                trace,
                &r.limits,
                &r.lemmas,
            ));
            let rank = occurrences.entry(key.clone()).or_insert(0);
            *rank += 1;
            Property {
                id: format!("{key}.{rank}"),
                line: r.line,
                kind: r.kind.clone(),
                statement: r.text.clone(),
                applied: r.applied.as_ref().map(|origin| {
                    let mut text = origin.clone();
                    if !r.bindings.is_empty() {
                        text.push_str(&format!(" · {}", r.bindings.join(", ")));
                    }
                    text
                }),
                expands: r.expansions.clone(),
                lemmas: r
                    .lemmas
                    .iter()
                    .filter_map(|lemma| match lemma {
                        Lemma::Price => Some(
                            "rounding intervals for nonnegative products and positive divisors",
                        ),
                        Lemma::Transfer => {
                            (stage != "entry").then_some("transfer prefix for every observer")
                        }
                    })
                    .collect(),
                evidence: match r.kind.as_str() {
                    "cover" if !r.effects.is_empty() => "feasible first contract error",
                    "cover" => "feasible modeled success",
                    "rejects" => "first local contract error and feasible rejection cases",
                    "reads" | "modifies" | "uses" => "upper bound on successful paths",
                    "ensures" => "guarantee on successful paths in the declared domain",
                    "confines" => {
                        "only these keys in the bound families may change, including renewals"
                    }
                    "requires" => "modeled local success in the joint domain",
                    "traps_if" => "excludes modeled success",
                    _ => "exact ordered requests in this category on success",
                },
            }
        })
        .collect();
    Entry {
        function: m.name.clone(),
        stage,
        signature: format!("{:?} -> {:?}", sig.args, sig.ret),
        reads: if rules.iter().any(|r| r.kind == "reads") {
            "bounded"
        } else {
            "open"
        },
        success: if rules.iter().any(|r| r.kind == "requires") {
            "explicit domain"
        } else {
            "conditional"
        },
        calls: rules
            .iter()
            .filter(|r| r.kind == "calls")
            .map(|r| r.effects.len())
            .sum(),
        replies: rules
            .iter()
            .filter(|r| r.kind == "calls")
            .flat_map(|r| r.effects.iter().map(|e| e.reply.clone()))
            .collect(),
        authority: statements(rules, &["requires_auth", "authorizes", "validates"]),
        permissions: statements(rules, &["reads", "modifies", "uses", "renews", "confines"]),
        properties,
    }
}

// Read the final Wasm section independently from source-level selection.
// Distinct exports which share an optimized function still need separate
// obligations. Reject empty modules as well as extra or missing names.
fn check_exports(p: &Program, wasm: &[u8]) -> Res<()> {
    use wasmparser::{ExternalKind, Parser, Payload};
    let mut functions = BTreeMap::new();
    for part in Parser::new(0).parse_all(wasm) {
        if let Payload::ExportSection(section) = part.map_err(|e| e.to_string())? {
            for item in section {
                let export = item.map_err(|e| e.to_string())?;
                if export.kind == ExternalKind::Func {
                    *functions.entry(export.name).or_insert(0usize) += 1;
                }
            }
        }
    }
    let expected = p
        .defs
        .functions
        .iter()
        .filter(|(_, s)| s.public)
        .map(|(name, _)| (name.as_str(), 1usize))
        .collect::<BTreeMap<_, _>>();
    if expected.is_empty() || functions != expected {
        return Err("Wasm function exports and proof obligations disagree".into());
    }
    Ok(())
}

impl Inventory {
    fn new(
        p: &Program,
        source: &str,
        goal: crate::OptimizationGoal,
        model: &str,
        wasm: &[u8],
        target: Option<&str>,
        profile: Option<&str>,
    ) -> Res<Self> {
        check_exports(p, wasm)?;
        if let Some(name) = profile {
            profile::check(p, name)?;
        }
        let mut entries = vec![];
        let mut dependencies = BTreeMap::new();
        for method in proof::plan(p, target)?.entries {
            dependencies.insert(
                method.name.clone(),
                proof::plan(p, Some(&method.name))?.calls,
            );
            entries.push(entry(p, method, "entry".into(), &method.rules));
            let mut level = method.iteration.as_ref();
            let mut depth = 0;
            while let Some(item) = level {
                depth += 1;
                entries.push(entry(p, method, format!("item {depth}"), &item.rules));
                level = item.next.as_deref();
            }
        }
        let invariants = p
            .defs
            .invariants
            .iter()
            .map(|claim| Property {
                id: fingerprint(&claim.law),
                line: claim.line,
                kind: "invariant".into(),
                statement: claim.text.clone(),
                applied: None,
                expands: vec![],
                lemmas: vec![],
                evidence: if target.is_some() {
                    "selected preservation steps only"
                } else {
                    "fresh constructor and all exported transitions, including loop steps"
                },
            })
            .collect();
        // Bodies used in a predicate may change its meaning even when the
        // name of the helper and the calling rule stay exactly the same.
        let views = compare::dependencies(p);
        Ok(Self {
            format: 1, compiler: env!("CARGO_PKG_VERSION"),
            source_prover: PROVER_REVISION,
            sdk: crate::SDK_COMPATIBILITY_VERSION, host_model: "soroban-env-host 30.0.1",
            solver: z3::full_version().to_string(), solver_timeout_ms: 30_000, protocol: 30,
            profile: profile.map(str::to_owned), optimization: goal,
            assumptions: vec![
                "Typed inputs and the modeled Soroban host, successful authorization and sufficient resources.",
                "Callers prove requests. External replies are symbolic. Settlement requires a separate linked check.",
                "Storage and business events roll back on an uncaught failure. Fees and diagnostics are outside these claims.",
                "Invariants cover fresh installations and successful transitions of this code with exclusive writes to its own storage.",
                "Authorization records are requests. Signatures, custom account acceptance and external settlement remain conditional.",
                "An omitted reads clause is open. Omitted modifications, host uses and exact event, authority and call lists allow none.",
                "Invariants concern successful method boundaries. Storage is restored before access. External upgrades or migrations need a new base.",
                "Cases witness satisfiability in the model, not a concrete ledger history.",
            ],
            entries, dependencies, invariants,
            abi_sha256: digest(&abi::encode(p)),
            schema_sha256: fingerprint((&p.defs.storage, &p.defs.types, views)),
            source_sha256: digest(source.as_bytes()), wasm_sha256: digest(wasm),
            model_sha256: digest(model.as_bytes()),
        })
    }
}

/// The inventory is intentionally separate from proof dispatch. The normal
/// verifier still has to discharge all source and lifted-Wasm obligations.
impl Checks {
    pub fn review(
        &self,
        wasm: &[u8],
        baseline: Option<&Path>,
        profile: Option<&str>,
    ) -> Check<Review> {
        let (source, goal) = compare::typed(&self.contracts)?;
        let mut p = build(source)?;
        p.defs.optimization = goal;
        proof::lower_sums(&mut p);
        if self.rattle_source != proof::model(&p, self.target.as_deref())?.0 {
            return Err("the proof model no longer matches the source".into());
        }
        if self.target.is_some() && (baseline.is_some() || profile.is_some()) {
            return Err("a proof comparison or profile requires the whole contract".into());
        }
        let inventory = Inventory::new(
            &p,
            source,
            goal,
            &self.rattle_source,
            wasm,
            self.target.as_deref(),
            profile,
        )?;
        let (changes, previous_model) = if let Some(file) = baseline {
            compare::check(file, &p, &inventory)?
        } else {
            (vec![], None)
        };
        Ok(Review {
            previous_model,
            inventory,
            changes,
            target: self.target.clone(),
        })
    }
}

impl Review {
    /// Render declarations without claiming a proof. The CLI prints this
    /// before verification for use when diagnosis itself fails.
    pub fn expand(&self) {
        println!("Expanded obligations (pending verification)");
        for e in &self.inventory.entries {
            println!("  {} [{}] {}", e.function, e.stage, e.signature);
            let mut origin = None;
            for r in &e.properties {
                if r.applied.as_ref() != origin {
                    origin = r.applied.as_ref();
                    if let Some(site) = origin {
                        println!("    {site}");
                    }
                }
                if r.kind == "rejects" {
                    println!("    rejects {{");
                    for formula in &r.expands {
                        println!("      {formula}");
                    }
                    println!("    }}");
                } else {
                    println!("    {} {{ {} }}", r.kind, r.statement);
                    for formula in &r.expands {
                        println!("      {formula}");
                    }
                }
            }
        }
        for inv in &self.inventory.invariants {
            println!("  invariant {{ {} }}", inv.statement);
        }
    }

    pub fn explain(&self) {
        let title = self.target.as_deref().unwrap_or("all exported entries");
        println!(
            "\nProof scope · {title} · Wasm {}",
            self.inventory.wasm_sha256
        );
        for e in &self.inventory.entries {
            println!(
                "  {} [{}] · {} · reads {} · {} external call sites",
                e.function, e.stage, e.success, e.reads, e.calls
            );
            let mut origin = None;
            for r in &e.properties {
                if r.applied.as_ref() != origin {
                    origin = r.applied.as_ref();
                    if let Some(site) = origin {
                        println!("    {site}");
                    }
                }
                println!(
                    "    {} L{} {} {{ {} }} · {}",
                    &r.id[..12],
                    r.line,
                    r.kind,
                    r.statement,
                    r.evidence
                );
                for lemma in &r.lemmas {
                    println!("      {lemma}");
                }
            }
        }
        println!("  Authority and external boundaries (requests on success)");
        for e in &self.inventory.entries {
            let authority = if e.authority.is_empty() {
                "no authority requests".into()
            } else {
                e.authority.join(" · ")
            };
            println!("    {} [{}] · {authority}", e.function, e.stage);
            if e.stage == "entry" {
                for link in &self.inventory.dependencies[&e.function] {
                    for external in &link.external {
                        println!(
                            "      {} → {external} · reply and settlement conditional",
                            link.caller
                        );
                    }
                }
            }
        }
        for i in &self.inventory.invariants {
            println!("  {} · {}", i.statement, i.evidence);
        }
        for note in &self.inventory.assumptions {
            println!("  {note}");
        }
    }

    /// A plan alone cannot issue a receipt. Check both its source theorem
    /// and the actual module here, then publish only the completed result.
    pub fn verify(
        &self,
        theorem: &crate::prover::Theorem,
        checks: &Checks,
        wasm: &[u8],
        directory: Option<&Path>,
        report: Option<crate::report::Report>,
    ) -> Check<()> {
        let (source, goal) = compare::typed(&checks.contracts)?;
        if self.target != checks.target
            || self.inventory.source_sha256 != digest(source.as_bytes())
            || self.inventory.optimization != goal
            || self.inventory.wasm_sha256 != digest(wasm)
            || self.inventory.model_sha256 != digest(checks.rattle_source.as_bytes())
            || self.inventory.model_sha256 != theorem.model_sha256
        {
            return Err(
                "the source theorem, review plan and artifact must belong to the same check".into(),
            );
        }
        // An old result is a bundle of commitments. Discharge its model
        // afresh when our new theorem does not already prove that model.
        if let Some(old) = &self.previous_model {
            crate::prover::prove(old, false)?.require()?;
        }
        let evidence = proof::verify(
            prepared(&checks.contracts)?,
            wasm,
            &checks.contracts,
            checks.scope(directory)?,
            report,
            self.inventory.profile.as_deref(),
            Some(&self.inventory.model_sha256),
        )?;
        if let Some(dir) = directory {
            fs::write(dir.join("model.rt"), &checks.rattle_source)?;
            self.save(dir)?;
        }
        evidence.summary();
        self.summary();
        Ok(())
    }

    fn summary(&self) {
        if let Some(profile) = &self.inventory.profile {
            println!("Checked profile {profile} · interface, local rules, authorization, events and positive cases");
        }
        for change in &self.changes {
            println!("  {change}");
        }
    }

    /// Publish last. A receipt with a mismatched index or model is stale.
    fn save(&self, directory: &Path) -> Check<()> {
        let index = fs::read(directory.join("queries.json"))?;
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let receipt = compare::document(&self.inventory, &index, time)?;
        use std::io::Write;
        let data = serde_json::to_string_pretty(&receipt)? + "\n";
        fs::File::create_new(directory.join("receipt.json"))?.write_all(data.as_bytes())?;
        Ok(())
    }
}
