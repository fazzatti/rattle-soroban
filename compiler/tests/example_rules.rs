//! Keep the examples' specifications independent of their implementations.
//! Each changed body must still compile and then fail the Wasm check for
//! the relevant business rule. Never edit or deploy the source files.
use rattle_soroban::{compile, compile_unverified, verifier::verify};

#[test]
fn recovery_cannot_ignore_the_approved_replacement() {
    let source = include_str!("../../examples/rwa/rwa.rt").replace(
        "target.is_some() && target.unwrap() == new_account",
        "target.is_some()",
    );
    let compiled = compile(&source, true).unwrap();
    assert_eq!(compiled.wasm, compile_unverified(&source).unwrap().wasm);
    let error = verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("recover_balance"), "{error}");
    assert!(
        error.contains("response(recovery).unwrap() == new_account"),
        "{error}"
    );
}

#[test]
fn a_recovery_must_consume_its_approval() {
    let source = include_str!("../../examples/rwa/policy.rt").replace(
        "persistent.remove(&DataKey::Recovery(from.address.clone()));",
        "",
    );
    let compiled = compile(&source, true).unwrap();
    assert_eq!(compiled.wasm, compile_unverified(&source).unwrap().wasm);
    let error = verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("transferred"), "{error}");
    assert!(error.contains("!Recovery.has(from.address)"), "{error}");
}

#[test]
fn recovery_must_carry_over_the_previous_wallet_spending() {
    let source = include_str!("../../examples/rwa/policy.rt").replace(
        "persistent.set(&DataKey::Sent(next_key), &carried);",
        "persistent.set(&DataKey::Sent(next_key), &0i128);",
    );
    let compiled = compile(&source, true).unwrap();
    assert_eq!(compiled.wasm, compile_unverified(&source).unwrap().wasm);
    let error = verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("transferred"), "{error}");
    assert!(error.contains(">= old(Sent["), "{error}");
}

#[test]
fn paying_the_operator_instead_of_the_vault_fails_the_token_call_rule() {
    let source = include_str!("../../examples/vault/vault.rt").replace(
        ".transfer(&from, &vault, &assets);",
        ".transfer(&from, &operator, &assets);",
    );
    let compiled = compile(&source, true).unwrap();
    assert_eq!(compiled.wasm, compile_unverified(&source).unwrap().wasm);
    let error = verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("deposit"), "{error}");
    assert!(error.contains("calls"), "{error}");
}

#[test]
fn a_zero_deposit_cannot_issue_shares() {
    let source = include_str!("../../examples/vault/vault.rt").replace(
        "let shares = Self::preview_deposit(env.clone(), assets);",
        "let shares = if assets == 0 { 1i128 } else { Self::preview_deposit(env.clone(), assets) };",
    );
    let compiled = compile(&source, true).unwrap();
    assert_eq!(compiled.wasm, compile_unverified(&source).unwrap().wasm);
    let error = verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("deposit"), "{error}");
    assert!(error.contains("assets == 0 && result == 0"), "{error}");
}

#[test]
fn a_positive_deposit_cannot_issue_an_extra_share() {
    let source = include_str!("../../examples/vault/vault.rt").replace(
        "let shares = Self::preview_deposit(env.clone(), assets);",
        "let shares = Self::preview_deposit(env.clone(), assets) + if assets > 0 { 1i128 } else { 0i128 };",
    );
    let compiled = compile(&source, true).unwrap();
    assert_eq!(compiled.wasm, compile_unverified(&source).unwrap().wasm);
    let error = verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("deposit"), "{error}");
    assert!(error.contains("vault::deposit_floor"), "{error}");
}

#[test]
fn royalties_are_measured_in_basis_points() {
    let source = include_str!("../../examples/collectible/collectible.rt").replace(
        ".div(&I256::from_i32(&env, 10000));",
        ".div(&I256::from_i32(&env, 1000));",
    );
    let compiled = compile(&source, true).unwrap();
    assert_eq!(compiled.wasm, compile_unverified(&source).unwrap().wasm);
    let error = verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("royalty_info"), "{error}");
    assert!(error.contains("10000"), "{error}");
}

#[test]
fn pickup_rejects_a_different_signer_recipient_boundary_or_final_status() {
    let source = include_str!("../../examples/pickup/pickup.rt");
    for (target, replacement, clause) in [
        (
            "recipient.require_auth();",
            "sender.require_auth();",
            "requires_auth",
        ),
        ("&recipient, &hold.amount", "&sender, &hold.amount", "calls"),
        (
            "timestamp() >= hold.deadline",
            "timestamp() > hold.deadline",
            "traps_if",
        ),
        ("hold.closed = true;", "hold.closed = false;", "ensures"),
        ("amount: hold.amount, refund", "amount: 0, refund", "emits"),
    ] {
        assert_eq!(source.matches(target).count(), 1);
        let wrong = source.replace(target, replacement);
        let module = compile(&wrong, true).unwrap();
        assert_eq!(module.wasm, compile_unverified(&wrong).unwrap().wasm);
        let failure = verify(&module.wasm, &module.checks.unwrap().contracts, None)
            .unwrap_err()
            .to_string();
        assert!(
            failure.contains("release") && failure.contains(clause),
            "{target} - {failure}"
        );
    }
}
