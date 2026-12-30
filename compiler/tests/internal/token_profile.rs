//! The method's own declaration can agree with an implementation that
//! uses a different event policy. The profile still owes a separate proof.
use super::*;
use crate::soroban::{prepared, review::profile};
use crate::verifier::Scope;

const FIXTURE: &str = include_str!("../../../examples/sep41/token.rt");
const PROFILE: &str = "sep41@0.5.2";

fn test_event(
    source: &str,
    changed: impl FnOnce(&mut Program),
    id: &str,
) -> crate::verifier::Result<()> {
    let m = crate::compile(source, true).unwrap();
    let checks = m.checks.unwrap();
    let mut p = prepared(&checks.contracts)?;
    profile::check(&p, PROFILE)?;
    backend::decode(&mut p, &m.wasm)?;
    changed(&mut p);
    let mut x = Execution::run(&p, p.methods.iter().find(|m| m.name == id).unwrap(), None)?;
    x.token_profile();
    x.prove("", true, false)?;
    Ok(())
}

#[test]
fn profile_may_not_omit_a_per_item_trace() {
    let mut p = crate::soroban::build(FIXTURE).unwrap();
    let mut batch = crate::soroban::build(include_str!("../../../examples/rwa/rwa.rt")).unwrap();
    let loop_body = batch
        .methods
        .iter_mut()
        .find(|m| m.name == "batch_transfer")
        .unwrap()
        .iteration
        .take();
    p.methods
        .iter_mut()
        .find(|m| m.name == "transfer")
        .unwrap()
        .iteration = loop_body;
    assert!(profile::check(&p, PROFILE)
        .unwrap_err()
        .contains("one whole-method trace"));
}

#[test]
fn enforce_the_profile_across_both_emission_modes() {
    for goal in [
        crate::OptimizationGoal::Cpu,
        crate::OptimizationGoal::Memory,
    ] {
        let m = crate::compile_for(FIXTURE, true, goal).unwrap();
        let checks = m.checks.unwrap();
        let p = prepared(&checks.contracts).unwrap();
        profile::check(&p, PROFILE).unwrap();
        super::super::verify(
            p,
            &m.wasm,
            &checks.contracts,
            Scope::Contract(None),
            None,
            Some(PROFILE),
            None,
        )
        .unwrap();
    }
}

#[test]
fn require_data_and_address_topics_independently_of_the_local_event_declaration() {
    for (id, name, change) in [
        ("transfer", "MuxedTransfer", "reorder"),
        ("transfer", "Transfer", "prefix"),
        ("transfer", "MuxedTransfer", "optional"),
        ("burn", "Burn", "missing_amount"),
        ("approve", "Approve", "no_deadline"),
        ("approve", "Approve", "wrong_format"),
    ] {
        let error = test_event(
            FIXTURE,
            |p| {
                let schema = p.defs.events.get_mut(name).unwrap();
                match change {
                    "reorder" => schema.topics.swap(0, 1),
                    "prefix" => schema.prefixes.push("another".into()),
                    "optional" => schema.fields[2].0 = "unbound".into(),
                    "missing_amount" => schema.fields[1].0 = "units".into(),
                    "no_deadline" => schema.fields[3].0 = "deadline".into(),
                    _ => schema.format = SingleValue,
                }
            },
            id,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("required topics"), "{change}: {error}");
    }
    test_event(
        FIXTURE,
        |p| p.defs.events.get_mut("Approve").unwrap().format = Sequence,
        "approve",
    )
    .unwrap();
}

#[test]
fn token_profile_checks_actual_event_values_and_replays_a_dropped_promise() {
    let source = FIXTURE
        .replace(
            "Approve(from, spender, amount, live_until_ledger)",
            "Approve(from, spender, 0, live_until_ledger)",
        )
        .replace(
            "Approve { owner: from, spender, amount, live_until_ledger }.publish",
            "Approve { owner: from, spender, amount: 0, live_until_ledger }.publish",
        );
    let m = crate::compile(&source, true).unwrap();
    let checks = m.checks.unwrap();
    checks.verify_wasm(&m.wasm, None, None).unwrap();
    let mut error = super::super::verify(
        prepared(&checks.contracts).unwrap(),
        &m.wasm,
        &checks.contracts,
        Scope::Contract(None),
        None,
        Some(PROFILE),
        None,
    )
    .err()
    .unwrap();
    let case = std::env::temp_dir().join(format!("rattle-profile-{}.json", std::process::id()));
    error
        .downcast_mut::<Violation>()
        .unwrap()
        .save(&checks, &case)
        .unwrap();
    let result = checks.replay_case(&m.wasm, &case, None);
    std::fs::remove_file(case).unwrap();
    assert!(result.unwrap().contains("required topics"));
}

#[test]
fn profile_requires_the_exact_public_signature_and_each_independent_rule() {
    let build = || crate::soroban::build(FIXTURE).unwrap();
    let mut p = build();
    assert!(profile::check(&p, "sep41@unknown")
        .unwrap_err()
        .contains("unknown verification profile"));
    p.defs.functions.get_mut("balance").unwrap().public = false;
    assert!(profile::check(&p, PROFILE)
        .unwrap_err()
        .contains("missing export balance"));
    p.defs.functions.get_mut("balance").unwrap().public = true;
    p.defs.functions.get_mut("balance").unwrap().ret = Ty::U32;
    assert!(profile::check(&p, PROFILE)
        .unwrap_err()
        .contains("unexpected signature for balance"));

    for kind in [
        "reads",
        "requires",
        "ensures",
        "requires_auth",
        "modifies",
        "emits",
        "traps_if",
    ] {
        let mut p = build();
        let burn = p.methods.iter_mut().find(|m| m.name == "burn").unwrap();
        burn.rules.retain(|rule| rule.kind != kind);
        let error = profile::check(&p, PROFILE).unwrap_err();
        let expected = if kind == "requires_auth" {
            "burn must request authorization from its first argument".to_string()
        } else {
            format!("burn needs {kind}")
        };
        assert!(error.contains(&expected), "{error}");
    }
}
