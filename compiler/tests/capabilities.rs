//! Every scenario must pass the real Rattle build and emit the same Wasm
//! as the unverified compiler. Each named method leaves a replayable query.
use rattle_soroban::compile_unverified;
use std::fs;

#[path = "support/case.rs"]
mod case;

#[test]
fn ownership_role_controls_deployment_upgrade_and_pause() {
    let source = include_str!("fixtures/control.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/upgrade.smt2").is_file());
}

#[test]
fn the_custom_account_checks_both_signatures_on_the_same_payload() {
    let source = include_str!("fixtures/account.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/__check_auth.smt2").is_file());
}

#[test]
fn the_relayer_binds_the_fee_and_forwards_the_exact_invocation() {
    let source = include_str!("fixtures/forwarder.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/forward.smt2").is_file());
}

#[test]
fn voting_uses_the_snapshot_and_execution_requires_the_timelock() {
    let source = include_str!("fixtures/governance.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/execute.smt2").is_file());
}

#[test]
fn vesting_never_releases_above_the_grant() {
    let source = include_str!("fixtures/vesting.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/release.smt2").is_file());
}

#[test]
fn airdrop_and_voting_bind_the_merkle_leaf_and_reject_a_second_use() {
    let source = include_str!("fixtures/distribution.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/claim.smt2").is_file());
}

#[test]
fn claim_registry_revocation_and_transfer_policy_compose() {
    let source = include_str!("fixtures/regulated.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/record.smt2").is_file());
}

#[test]
fn cap_and_account_policy_protect_issuance_and_voting_units() {
    let source = include_str!("fixtures/asset.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/delegate.smt2").is_file());
}

#[test]
fn an_external_verifier_must_accept_the_change_before_commitment() {
    let source = include_str!("fixtures/private_transfer.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/submit.smt2").is_file());
}

#[test]
fn the_weighted_wallet_checks_signers_recipient_and_daily_spending() {
    let source = include_str!("fixtures/wallet.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/send.smt2").is_file());
}

#[test]
fn lazy_migration_preserves_the_grant_and_removes_the_old_key() {
    let source = include_str!("fixtures/migration.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/migrate.smt2").is_file());
}

#[test]
fn the_registry_call_binds_nested_country_records_to_the_correct_account() {
    let source = include_str!("fixtures/registry_client.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/lookup.smt2").is_file());
}

#[test]
fn checked_numeric_failures_remain_reachable_and_return_none() {
    let source = include_str!("fixtures/checked.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/divisor.smt2").is_file());
}

#[test]
fn the_treasury_authorizes_one_exact_nested_transfer() {
    let source = include_str!("fixtures/delegation.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/pay.smt2").is_file());
}

#[test]
fn the_settlement_receipt_binds_asset_amount_recipient_and_reference() {
    let source = include_str!("fixtures/settlement.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/settle.smt2").is_file());
}

#[test]
fn the_complete_contract_type_surface_builds_with_both_verifiers() {
    let source = include_str!("fixtures/builtins.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/rescale.smt2").is_file());
}

#[test]
fn ledger_effects_random_value_bounds_and_authorization_payloads_are_declared() {
    let source = include_str!("fixtures/lifecycle.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/register.smt2").is_file());
}

#[test]
fn map_iteration_binds_each_key_to_its_own_amount_and_checks_the_limit() {
    let source = include_str!("fixtures/iteration.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/allocate.smt2").is_file());
}

#[test]
fn delegated_account_limits_the_target_method_and_signer() {
    let source = include_str!("fixtures/delegated_account.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/__check_auth.smt2").is_file());
}

#[test]
fn the_publisher_binds_its_executable_reference_deployments_to_a_specific_tag() {
    let source = include_str!("fixtures/executable_refs.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/publish.smt2").is_file());
}

#[test]
fn local_recovery_and_propagation_obey_the_declared_rollback_rules() {
    let source = include_str!("fixtures/fallible.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/reserve.smt2").is_file());
}

#[test]
fn fallible_clients_preserve_the_call_and_handle_one_error_channel() {
    let source = include_str!("fixtures/fallible_client.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/forward.smt2").is_file());
}

#[test]
fn sdk_updates_and_events_build_with_both_provers() {
    let source = include_str!("fixtures/sdk_storage.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/bump.smt2").is_file());
    assert!(c.0.join("proof/attempt.smt2").is_file());
}

#[test]
fn sdk_executable_references_and_upgrades_build_with_both_provers() {
    let source = include_str!("fixtures/sdk_releases.rt");
    let c = case::Case::new();
    c.build(source, &["--smt-dir", "proof"], None);
    assert_eq!(
        fs::read(c.out()).unwrap(),
        compile_unverified(source).unwrap().wasm
    );
    assert!(c.0.join("proof/upgrade.smt2").is_file());
    assert!(c.0.join("proof/follow.smt2").is_file());
}
