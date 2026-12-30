//! Integrity controls at the review API boundary. A document with
//! matching hashes still has to survive reconstruction and a fresh proof.
use super::super::isolated::Case;
use super::*;
use serde_json::json;

const WRONG: &str = include_str!("../../../examples/proof-review/wrong.rt");
const SUPPLY: &str = r#"#![dialect(Rust)]
#![soroban]
#[instance] static Supply:i128;
#[persistent] static Shares:Table<Address,i128>;
invariant { Supply == sum(Shares) }
#[contract] pub fn __constructor() modifies { Supply } { Supply.set(0); }
#[contract] pub fn balance(owner:Address) -> i128 reads { Shares[owner] } { Shares.get_or(owner,0) }
"#;

#[test]
fn invalid_specifications_exports_and_prover_pins_stop_the_review() {
    let m = crate::compile(SUPPLY, true).unwrap();
    let mut checks = m.checks.unwrap();
    for invalid in [b"invalid!".as_slice(), b"\0asm\x01\0\0\0\x07\x02\x01\0"] {
        assert!(checks.review(invalid, None, None).is_err());
    }
    checks.contracts[0].typed = None;
    assert!(compare::typed(&checks.contracts).is_err());
    assert!(compare::typed(&[]).is_err());
    let c = Case::new();
    fs::write(c.0.join("UPSTREAM_COMMIT"), "stale").unwrap();
    assert!(compare::resources(&c.0)
        .unwrap_err()
        .to_string()
        .contains("release pin"));
}

#[test]
fn preservation_is_checked_for_all_entries_and_invariants() {
    let inventory = |source: &str| {
        let m = crate::compile(source, true).unwrap();
        m.checks
            .unwrap()
            .review(&m.wasm, None, None)
            .unwrap()
            .inventory
    };
    let less = SUPPLY.replace("invariant { Supply == sum(Shares) }", "");
    let p = build(SUPPLY).unwrap();
    let q = build(&less).unwrap();
    let err = compare::preserve(&p, inventory(SUPPLY), &q, &inventory(&less)).unwrap_err();
    assert!(err.to_string().contains("lost invariant"), "{err}");
    let extra = compare::preserve(&q, inventory(&less), &p, &inventory(SUPPLY)).unwrap();
    assert!(extra.iter().any(|s| s.contains("added invariant")));
    let mut incomplete = inventory(SUPPLY);
    incomplete.entries.clear();
    assert!(compare::preserve(&p, inventory(SUPPLY), &p, &incomplete)
        .unwrap_err()
        .to_string()
        .contains("missing entry proof"));
}

#[test]
fn self_consistent_file_hashes_are_not_proof_of_a_false_guarantee() {
    let c = Case::new();
    let m = crate::compile(WRONG, true).unwrap();
    let checks = m.checks.unwrap();
    let review = checks.review(&m.wasm, None, None).unwrap();
    let spec = serde_json::to_vec(&checks.contracts).unwrap();
    let index = json!({
        "format":1, "model_sha256":review.inventory.model_sha256, "wasm_sha256":digest(&m.wasm),
        "spec_sha256":digest(&spec), "queries":{}, "cases":{}, "profile":null
    });
    fs::write(c.0.join("spec.json"), &spec).unwrap();
    fs::write(c.0.join("model.rt"), &checks.rattle_source).unwrap();
    fs::write(c.0.join("queries.json"), index.to_string()).unwrap();
    review.save(&c.0).unwrap();
    assert!(review.save(&c.0).is_err());
    let err = checks
        .review(&m.wasm, Some(&c.0.join("receipt.json")), None)
        .err()
        .unwrap();
    assert!(err.to_string().contains("ensures"), "{err}");
}
