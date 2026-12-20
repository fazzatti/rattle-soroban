//! Effect checks must fail on the optimized instructions, even if the
//! numeric postcondition still holds.
#[path = "support/case.rs"]
mod case;

use case::{Case, CLI};
use rattle_soroban::compile;
use serde_json::Value;
use std::{fs, process::Command};

const SOURCE: &str = r#"#![dialect(Rust)]

#[contract]
pub fn __constructor(admin: Address) {
    storage::set("admin", admin);
}

#[contract]
pub fn save(x: u32) -> u32
    requires_auth { admin }
    modifies { total }
    emits { Saved(result) }
    ensures { result == x }
    ensures { total == result }
{
    auth::require("admin");
    storage::set("total", x);
    events::emit("Saved", x);
    x
}
"#;

#[test]
fn effects_survive_export_and_independent_replay() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    let spec: Value =
        serde_json::from_slice(&fs::read(case.0.join("proof/spec.json")).unwrap()).unwrap();
    let effects = &spec[1]["effects"];
    assert_eq!(effects["requires_auth"]["value"], "admin");
    assert_eq!(effects["emits"]["value"]["topic"], "Saved");
    assert_eq!(effects["emits"]["value"]["result"], true);
    assert_eq!(effects["modifies"]["value"][0], "total");
    assert!(case.0.join("proof/__constructor.smt2").is_file());
    case.run(
        Command::new(CLI)
            .env("PATH", &case.0)
            .args(["verify", "proof/spec.json", "out/test.wasm"]),
        None,
    );
}

#[test]
fn a_declaration_cannot_replace_the_runtime_authorization_check() {
    let case = Case::new();
    let source = SOURCE.replace("auth::require(\"admin\");", "");
    let error = case.build(
        &source,
        &["--smt-dir", "proof"],
        Some("requires_auth { admin }"),
    );
    assert!(error.contains("Auth calls"), "{error}");
    assert!(!case.out().exists());
    assert!(!case.0.join("proof").exists());
}

#[test]
fn checking_authorization_after_storage_is_too_late() {
    let case = Case::new();
    let source = SOURCE
        .replace("auth::require(\"admin\");", "")
        .replace("events::emit", "auth::require(\"admin\"); events::emit");
    let error = case.build(&source, &[], Some("requires_auth { admin }"));
    assert!(error.contains("after a write or event"), "{error}");
    assert!(!case.out().exists());
}

#[test]
fn checking_authorization_after_an_event_is_too_late() {
    let case = Case::new();
    let source = SOURCE
        .replace("events::emit(\"Saved\", x);", "")
        .replace("auth::require", "events::emit(\"Saved\", x); auth::require");
    let error = case.build(&source, &[], Some("requires_auth { admin }"));
    assert!(error.contains("after a write or event"), "{error}");
}

#[test]
fn authorization_for_the_wrong_address_key_fails() {
    let case = Case::new();
    let source = SOURCE.replace("auth::require(\"admin\")", "auth::require(\"other\")");
    case.build(&source, &[], Some("requires_auth { admin }"));
    assert!(!case.out().exists());
}

#[test]
fn numeric_storage_cannot_overwrite_the_owner() {
    let source = SOURCE.replace(
        "storage::set(\"total\", x);",
        "storage::set(\"admin\", x); storage::set(\"total\", x);",
    );
    let error = compile(&source, false).err().unwrap();
    assert!(error.contains("reserved for authorization"), "{error}");
}

#[test]
fn authorization_requires_a_constructor_binding() {
    let source = SOURCE.replace("requires_auth { admin }", "requires_auth { x }");
    let error = compile(&source, false).err().unwrap();
    assert!(error.contains("stored constructor address"), "{error}");
}

#[test]
fn unauthorized_extra_key_fails_even_when_named_in_ensures() {
    let case = Case::new();
    let source = SOURCE
        .replace(
            "ensures { total == result }",
            "ensures { total == result } ensures { extra == result }",
        )
        .replace("events::emit", "storage::set(\"extra\", x); events::emit");
    case.build(&source, &[], Some("modifies { total }"));
    assert!(!case.out().exists());
}

#[test]
fn empty_write_set_forbids_an_otherwise_correct_write() {
    let case = Case::new();
    let source = SOURCE.replace("modifies { total }", "modifies { }");
    case.build(&source, &[], Some("modifies"));
    assert!(!case.out().exists());
}

#[test]
fn a_missing_event_fails() {
    let case = Case::new();
    let source = SOURCE.replace("events::emit(\"Saved\", x);", "");
    case.build(&source, &[], Some("emits { Saved(result) }"));
    assert!(!case.out().exists());
}

#[test]
fn the_wrong_event_topic_fails() {
    let case = Case::new();
    let source = SOURCE.replace("events::emit(\"Saved\"", "events::emit(\"Other\"");
    let error = case.build(&source, &[], Some("emits { Saved(result) }"));
    assert!(error.contains("Event Other"), "{error}");
}

#[test]
fn publishing_twice_fails() {
    let case = Case::new();
    let source = SOURCE.replace("events::emit", "events::emit(\"Saved\", x); events::emit");
    case.build(&source, &[], Some("exactly once"));
    assert!(!case.out().exists());
}

#[test]
fn the_event_payload_must_equal_the_return_value() {
    let case = Case::new();
    let source = SOURCE.replace("events::emit(\"Saved\", x)", "events::emit(\"Saved\", 0)");
    case.build(&source, &[], Some("emits { Saved(result) }"));
    assert!(!case.out().exists());
}

#[test]
fn topic_only_clause_allows_a_different_u32_payload() {
    let case = Case::new();
    let source = SOURCE
        .replace("Saved(result)", "Saved")
        .replace("events::emit(\"Saved\", x)", "events::emit(\"Saved\", 0)");
    case.build(&source, &[], None);
    assert!(case.out().is_file());
}

#[test]
fn events_before_a_trap_are_rejected() {
    let case = Case::new();
    let source = r#"#![dialect(Rust)]
        #[contract] pub fn f(x: u32) -> u32
            requires { x < u32::MAX }
            traps_if { x == u32::MAX }
            emits { Before }
            ensures { result == x + 1 }
        { events::emit("Before", x); x + 1 }"#;
    case.build(source, &[], Some("event before trap"));
    assert!(!case.out().exists());
}

#[test]
fn replay_rechecks_event_topic_against_the_optimized_bytes() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    let path = case.0.join("proof/spec.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest[1]["effects"]["emits"]["value"]["topic"] = "Other".into();
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    case.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm"]),
        Some("emits { Other(result) }"),
    );
}

#[test]
fn duplicate_effects_are_rejected() {
    let source = SOURCE.replace(
        "emits { Saved(result) }",
        "emits { Saved } emits { Saved(result) }",
    );
    let error = compile(&source, false).err().unwrap();
    assert!(error.contains("duplicate emits"), "{error}");
}

#[test]
fn an_event_topic_must_fit_a_short_symbol() {
    let source = SOURCE.replace("Saved(result)", "SavedEvent(result)");
    let error = compile(&source, false).err().unwrap();
    assert!(error.contains("short event symbol"), "{error}");
}

#[test]
fn replay_rejects_an_owner_constructor_with_a_different_key() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    let path = case.0.join("proof/spec.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest[0]["args"][0] = "other".into();
    manifest[1]["effects"]["requires_auth"]["value"] = "other".into();
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    case.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm"]),
        Some("unexpected Soroban interface"),
    );
}

#[test]
fn replay_cannot_remove_the_authorization_requirement() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    let path = case.0.join("proof/spec.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest[1]["effects"]
        .as_object_mut()
        .unwrap()
        .remove("requires_auth");
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    case.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm"]),
        Some("unexpected authorization request"),
    );
}

#[test]
fn an_undeclared_event_cannot_be_silently_ignored() {
    let case = Case::new();
    let source = SOURCE.replace("emits { Saved(result) }", "");
    case.build(&source, &[], Some("undeclared event"));
    assert!(!case.out().exists());
}

#[test]
fn an_empty_modifies_list_is_preserved_on_replay() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    let path = case.0.join("proof/spec.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest[1]["effects"]["modifies"]["value"] = serde_json::json!([]);
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    case.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm"]),
        Some("modifies"),
    );
}

#[test]
fn replay_without_modifies_cannot_infer_write_permission_from_ensures() {
    let case = Case::new();
    case.build(SOURCE, &["--smt-dir", "proof"], None);
    let path = case.0.join("proof/spec.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest[1]["effects"]
        .as_object_mut()
        .unwrap()
        .remove("modifies");
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = case.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm"]),
        Some("Unexpected write to 'total'"),
    );
    assert!(error.contains("modifies { total }"), "{error}");
}

#[test]
fn a_read_declaration_does_not_grant_write_access() {
    let case = Case::new();
    let source = r#"#![dialect(Rust)]
        #[contract] pub fn get() -> u32
            reads { count }
            ensures { result == old(count) }
        {
            let n = storage::get_or_default("count", 0);
            storage::set("count", n);
            n
        }"#;
    case.build(source, &[], Some("Unexpected write to 'count'"));
    assert!(!case.out().exists());
}

#[test]
fn reading_the_owner_for_authorization_counts_as_storage_access() {
    let case = Case::new();
    let source = SOURCE.replace("modifies { total }", "reads { } modifies { total }");
    let error = case.build(&source, &[], Some("Unexpected read of 'admin'"));
    assert!(error.contains("reads"), "{error}");
    assert!(!case.out().exists());
}

#[test]
fn a_read_set_survives_export_and_is_enforced_during_replay() {
    let case = Case::new();
    let source = r#"#![dialect(Rust)]
        #[contract] pub fn get() -> u32
            reads { count }
            ensures { result == old(count) }
        { storage::get_or_default("count", 0) }"#;
    let stdout = case.build(source, &["--smt-dir", "proof", "--verbose"], None);
    assert!(stdout.contains("Read-only access to count"));
    let path = case.0.join("proof/spec.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(manifest[0]["effects"]["reads"]["value"][0], "count");
    manifest[0]["effects"]["reads"]["value"] = serde_json::json!([]);
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    case.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm"]),
        Some("Unexpected read of 'count'"),
    );
}

#[test]
fn unknown_read_keys_are_rejected() {
    let source = SOURCE.replace("modifies { total }", "reads { typo } modifies { total }");
    let error = compile(&source, true).err().unwrap();
    assert!(
        error.contains("unknown or duplicate reads key 'typo'"),
        "{error}"
    );
}

#[test]
fn a_duplicate_reads_clause_is_rejected() {
    let source = SOURCE.replace(
        "modifies { total }",
        "reads { admin } reads { total } modifies { total }",
    );
    let error = compile(&source, true).err().unwrap();
    assert!(error.contains("duplicate reads clause"), "{error}");
}
