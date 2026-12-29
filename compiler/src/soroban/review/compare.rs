//! A stored receipt is a review baseline, never a solver input. Rebuild
//! its inventory from the typed source before comparing any properties.
use super::*;
use serde_json::{json, Value};

pub(super) fn typed(specs: &[Contract]) -> Check<(&str, crate::OptimizationGoal)> {
    if let [c] = specs {
        if let Some(source) = &c.typed {
            return Ok((source, c.optimization));
        }
    }
    Err("proof review requires a typed Soroban contract".into())
}

pub(super) fn dependencies(p: &Program) -> Vec<(&String, &Code)> {
    p.methods
        .iter()
        .filter(|m| p.defs.views.contains(&m.name))
        .map(|m| (&m.name, &m.code))
        .collect()
}

fn hash_file(path: impl AsRef<Path>) -> Check<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

pub(super) fn resources(prover: &Path) -> Check<BTreeMap<&'static str, String>> {
    if fs::read_to_string(prover.join("UPSTREAM_COMMIT"))?.trim() != super::PROVER_REVISION {
        return Err("the installed prover differs from the release pin".into());
    }
    let mut resources = BTreeMap::new();
    for path in [
        "rattle",
        "theorem.args",
        "UPSTREAM_COMMIT",
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        "elfuse",
        "bazel-out/k8-fastbuild/bin/bazel/logic.hashes",
        "bazel-out/k8-fastbuild/bin/library/core/core.rti",
        "bazel-out/k8-fastbuild/bin/library/core/core.contracts",
    ] {
        resources.insert(path, hash_file(prover.join(path))?);
    }
    Ok(resources)
}

pub(super) fn document(inventory: &Inventory, index: &[u8], time: u64) -> Check<Value> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let resources = resources(&crate::prover::resources(&exe))?;
    Ok(json!({
        "inventory": inventory,
        "completed_unix_seconds":time,
        "compiler_sha256": hash_file(&exe)?,
        "prover_sha256": resources,
        "queries_sha256": digest(index),
        "stages": ["source projection", "lifted Wasm"],
        "status":"proved",
    }))
}

// Reject cropped, concatenated and mislabeled files even when supplied
// with an updated digest. No text from a stored query goes to our solver.
fn query(body: &str, label: &str, result: &str, wasm: &str) -> bool {
    let header = format!("; {label} {result}, wasm sha256 {wasm}\n");
    let code = body
        .lines()
        .map(|line| line.split(';').next().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    body.starts_with(&header)
        && code.contains("(assert")
        && code.matches("(check-sat)").count() == 1
        && code.trim_end().ends_with("(check-sat)")
}

fn previous(file: &Path) -> Check<(Program, Inventory, String)> {
    let file = file.canonicalize()?;
    let root = file.parent().ok_or("expected a receipt file")?;
    let receipt: Value = serde_json::from_slice(&fs::read(&file)?)?;
    let index = fs::read(root.join("queries.json"))?;
    let record: Value = serde_json::from_slice(&index)?;
    let spec = fs::read(root.join("spec.json"))?;
    let contracts: Vec<Contract> = serde_json::from_slice(&spec)?;
    let (source, goal) = typed(&contracts)?;
    let mut p = build(source)?;
    p.defs.optimization = goal;
    proof::lower_sums(&mut p);
    let module = crate::compile_for(source, true, goal)?;
    let checks = module.checks.unwrap();
    let profile = receipt["inventory"]["profile"].as_str();
    let known = Inventory::new(
        &p,
        source,
        goal,
        &checks.rattle_source,
        &module.wasm,
        None,
        profile,
    )?;
    let time = receipt["completed_unix_seconds"]
        .as_u64()
        .ok_or("missing receipt timestamp")?;
    if time
        > std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs()
        || document(&known, &index, time)? != receipt
        || record["format"] != 1
        || record["profile"] != receipt["inventory"]["profile"]
        || record["model_sha256"] != known.model_sha256
        || record["spec_sha256"] != digest(&spec)
        || record["wasm_sha256"] != known.wasm_sha256
        || digest(&fs::read(root.join("model.rt"))?) != known.model_sha256
    {
        return Err("stale baseline: compiler, model, specification or proof index changed".into());
    }
    let queries = record["queries"].as_object().ok_or("missing query list")?;
    let cases = record["cases"].as_object().ok_or("missing case list")?;
    // Re-run the reconstructed module. No data read from the receipt is
    // used as a proof hypothesis. Include induction and per-item units.
    let fresh = proof::verify(
        prepared(&checks.contracts)?,
        &module.wasm,
        &checks.contracts,
        crate::verifier::Scope::Contract(None),
        None,
        profile,
        Some(&known.model_sha256),
    )?;
    let indexed = queries
        .keys()
        .chain(cases.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    if fresh.files != indexed
        || indexed.len() != queries.len() + cases.len()
        || record["units"] != serde_json::to_value(&fresh.units)?
    {
        return Err("incomplete proof index: query or case set changed".into());
    }
    for (name, hash) in queries.iter().chain(cases) {
        let file = root.join(name).canonicalize()?;
        if !file.starts_with(root) || *hash != hash_file(&file)? {
            return Err(format!("invalid or changed baseline query {name}").into());
        }
        let body = fs::read_to_string(file)?;
        if cases.contains_key(name) {
            let (id, n) = name
                .strip_prefix("cases/")
                .and_then(|s| s.strip_suffix(".json"))
                .and_then(|s| s.rsplit_once('.'))
                .ok_or("invalid witness path")?;
            let case: Value = serde_json::from_str(&body)?;
            if case["expect"] != "sat"
                || !case["arguments"].is_object()
                || case["label"] != record["units"][id]["cases"][n.parse::<usize>()?]
                || !query(
                    case["query"].as_str().unwrap_or(""),
                    id,
                    "witness",
                    &known.wasm_sha256,
                )
            {
                return Err("invalid or incomplete witness evidence".into());
            }
        } else {
            let unit = name
                .strip_suffix(".smt2")
                .ok_or("invalid counterexample path")?;
            let label = unit
                .strip_prefix("induction/")
                .map_or_else(|| unit.into(), |path| path.replace('/', " induction "));
            if !query(&body, &label, "counterexample", &known.wasm_sha256) {
                return Err("invalid counterexample query".into());
            }
        }
    }
    Ok((p, known, checks.rattle_source))
}

fn logic(kind: &str) -> bool {
    matches!(kind, "requires" | "ensures" | "traps_if")
}

fn ordered(e: &Entry) -> Vec<&str> {
    e.properties
        .iter()
        .filter(|r| !logic(&r.kind) && !matches!(r.kind.as_str(), "rejects" | "cover"))
        .map(|r| r.id.as_str())
        .collect()
}

pub(super) fn check(
    file: &Path,
    p: &Program,
    current: &Inventory,
) -> Check<(Vec<String>, Option<String>)> {
    let (prior, old, old_model) = previous(file)?;
    let changes = preserve(&prior, old, p, current)?;
    Ok((
        changes,
        (current.model_sha256 != digest(old_model.as_bytes())).then_some(old_model),
    ))
}

pub(super) fn preserve(
    prior: &Program,
    old: Inventory,
    p: &Program,
    current: &Inventory,
) -> Check<Vec<String>> {
    if current.profile != old.profile
        || current.schema_sha256 != old.schema_sha256
        || current.abi_sha256 != old.abi_sha256
        || current.assumptions != old.assumptions
    {
        return Err(
            "review required: the ABI, storage, views, profile or assumptions changed".into(),
        );
    }
    for before in &old.invariants {
        if !current.invariants.iter().any(|i| i.id == before.id) {
            return Err(format!("lost invariant: {}", before.statement).into());
        }
    }
    let mut changes = vec![];
    if old.optimization != current.optimization {
        changes.push(format!(
            "Optimization goal changed from {:?} to {:?}. Both artifacts checked.",
            old.optimization, current.optimization
        ));
    }
    for before in old.entries {
        let name = &before.function;
        let after = current
            .entries
            .iter()
            .find(|e| e.function == *name && e.stage == before.stage)
            .ok_or_else(|| format!("{name}: missing {} proof", before.stage))?;
        if ordered(&before) != ordered(after) {
            return Err(format!(
                "{name}: changed permission, authority or ordered trace. Review required."
            )
            .into());
        }
        let mut reason = None;
        for rule in &before.properties {
            if !after.properties.iter().any(|r| r.id == rule.id) {
                if !logic(&rule.kind) {
                    return Err(
                        format!("{name}: lost {} {{ {} }}", rule.kind, rule.statement).into(),
                    );
                }
                reason = Some(format!("{} {{ {} }}", rule.kind, rule.statement));
            }
        }
        for rule in &after.properties {
            if !before.properties.iter().any(|r| r.id == rule.id) {
                changes.push(format!(
                    "{name}: added {} {{ {} }}",
                    rule.kind, rule.statement
                ));
                if rule.kind == "requires" {
                    reason = Some("the previous input domain".into());
                }
            }
        }
        if let Some(what) = reason {
            if before.stage != "entry" || !proof::refines(prior, p, name)? {
                return Err(format!(
                    "{name}: cannot establish preservation of {what}. Review required."
                )
                .into());
            }
            changes.push(format!(
                "{name}: changed predicates preserve the previous guarantees"
            ));
        }
    }
    for now in &current.invariants {
        if !old.invariants.iter().any(|i| i.id == now.id) {
            changes.push(format!("added invariant: {}", now.statement));
        }
    }
    changes.push("Previous guarantees retained.".into());
    Ok(changes)
}
