//! A dependency is a concrete contract plus its statements and artifact.
//! Reference and candidate approvals are never interchangeable.
#[path = "support/directory.rs"]
mod directory;
use directory::{Case, CLI};
use rattle_soroban::{compile_for, review::linked, verifier::digest, OptimizationGoal};
use std::{fs, path::Path, process::Command};

const MANIFEST: &str = include_str!("../../examples/regulated-vault.toml");

#[test]
fn regulated_redemption_requires_fresh_proofs_for_every_role() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/regulated-vault.toml");
    let c = Case::new();
    let bundle = c.0.join("bundle");
    let result = Command::new(CLI)
        .arg("verify-linked")
        .arg(&path)
        .arg("--smt-dir")
        .arg(&bundle)
        .output()
        .unwrap();
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(
        result.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for evidence in [
        "regulated-vault@1",
        "error 3 and rollback",
        "error 4 and rollback",
        "one debit and one payout",
        "Alice authorizes",
        "1..=20,000,000",
        "role",
    ] {
        assert!(text.contains(evidence), "{text}");
    }
    let index: serde_json::Value =
        serde_json::from_slice(&fs::read(bundle.join("link.json")).unwrap()).unwrap();
    assert_eq!(index["files"].as_object().unwrap().len(), 27);
    assert_eq!(index["steps"].as_array().unwrap().len(), 9);
    assert_eq!(index["steps"][4]["committed"], false);
    assert_eq!(index["steps"][8]["committed"], true);
    assert!(linked::verify(&path, false, Some(&bundle))
        .unwrap_err()
        .to_string()
        .contains("new directory"));
    let live = linked::verify(&path, false, None).unwrap();
    for line in live {
        assert!(text.contains(&line), "{line}");
    }
    let stopped = Command::new(CLI)
        .arg("verify-linked")
        .arg(&path)
        .env("RATTLE_PROVER_TIMEOUT_SECONDS", "0")
        .output()
        .unwrap();
    assert!(!stopped.status.success());
    assert!(String::from_utf8_lossy(&stopped.stderr).contains("positive integer"));
    assert!(!Command::new(CLI)
        .arg("verify-linked")
        .arg(path)
        .arg("--unknown")
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
fn rebinding_only_the_source_cannot_change_an_approved_role() {
    let c = Case::new();
    let contract = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn own(x:u32)->u32 ensures { result == x } {x}"#;
    let m = compile_for(contract, true, OptimizationGoal::Cpu).unwrap();
    let path = c.0.join("link.toml");
    let file = c.0.join("test.rt");
    fs::write(&file, contract).unwrap();
    let mut manifest = "profile = \"regulated-vault@1\"\nprotocol = 30\n".to_string();
    for role in ["vault", "asset", "policy"] {
        manifest += &format!(
            "\n[{role}]\nsource = \"test.rt\"\nsource_sha256 = \"{}\"\nwasm_sha256 = \"{}\"\n",
            digest(contract.as_bytes()),
            digest(&m.wasm)
        );
    }
    let reject = |input: &str, expected: &str| {
        fs::write(&path, input).unwrap();
        let e = linked::verify(&path, false, None).unwrap_err().to_string();
        assert!(e.contains(expected), "{e}");
    };
    reject(
        &MANIFEST.replace("protocol = 30", "protocol = 31"),
        "protocol 30",
    );
    reject(
        &manifest.replace("test.rt", &file.display().to_string()),
        "local to the manifest",
    );
    reject(
        &manifest.replace(&digest(contract.as_bytes()), "changed"),
        "source changed",
    );
    reject(
        &manifest.replace(&digest(&m.wasm), "changed"),
        "Wasm changed",
    );
    reject(&manifest, "missing Supply");
    fs::write(&path, manifest).unwrap();

    let outcome = Command::new(CLI)
        .arg("verify-linked")
        .arg(&path)
        .arg("--verbose")
        .output()
        .unwrap();
    assert!(!outcome.status.success());
    assert!(String::from_utf8_lossy(&outcome.stderr).contains("missing Supply"));
}
