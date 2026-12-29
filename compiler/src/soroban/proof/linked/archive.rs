//! Emit the exact three local bundles and nine transition checks. The
//! final index is the sole completion marker. A partially written run
//! cannot be consumed as a verified link.
use super::*;
use serde_json::{json, Value as Json};
use std::io::Write;

#[derive(Debug)]
pub(super) struct Transition {
    pub title: String,
    pub obligations: Vec<String>,
    pub violation: Vec<Bool>,
    pub endpoints: Vec<(u32, Vec<Bool>)>,
    pub committed: bool,
}

pub(super) fn save(
    root: &Path,
    manifest: &str,
    steps: Vec<Transition>,
    report: &[String],
) -> Check<()> {
    let hash = digest(manifest.as_bytes());
    let mut roles = BTreeMap::new();
    for role in ["vault", "asset", "policy"] {
        let receipt = fs::read(root.join(role).join("receipt.json"))?;
        roles.insert(role, digest(&receipt));
    }
    let mut files = BTreeMap::new();
    let mut rows: Vec<Json> = vec![];
    let mut write = |path: String, data: String| -> Check<()> {
        fs::File::create_new(root.join(&path))?.write_all(data.as_bytes())?;
        files.insert(path, digest(data.as_bytes()));
        Ok(())
    };
    let directory = root.join("transitions");
    fs::create_dir(&directory)?;
    for (i, step) in steps.into_iter().enumerate() {
        let unit = format!("step-{:02}", i + 1);
        let query = |terms: &[Bool]| -> Check<String> {
            Ok(solve::archive(terms, &hash, &unit, false)?.replacen(
                "wasm sha256",
                "manifest sha256",
                1,
            ))
        };
        write(format!("transitions/{unit}.smt2"), query(&step.violation)?)?;
        for (n, witness) in step.endpoints {
            let smt = query(&witness)?.replacen("counterexample,", "witness,", 1);
            let case = json!({"expect":"sat", "arguments":{"redemption":n.to_string()},
                "query":smt, "label":step.title});
            write(
                format!("transitions/{unit}-{n}.json"),
                serde_json::to_string_pretty(&case)? + "\n",
            )?;
        }
        rows.push(json!({"id":unit, "label":step.title, "obligations":step.obligations, "committed":step.committed}));
    }
    let record = json!({
        "format":1, "profile":"regulated-vault@1", "protocol":30,
        "manifest_sha256":hash, "receipts":roles, "files":files, "steps":rows,
        "scope":report, "status":"proved",
    });
    let data = serde_json::to_string_pretty(&record)? + "\n";
    fs::File::create_new(root.join("link.json"))?.write_all(data.as_bytes())?;
    Ok(())
}
