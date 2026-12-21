use super::*;
use soroban_sdk::{vec, Symbol};

struct Registry {
    token: Pair,
    policy: Pair,
    admin: Address,
    manager: Address,
    alice: Address,
    bob: Address,
}

fn registry() -> Registry {
    let policy_code = bytes("policy");
    let (token, [admin, manager, alice, bob, contract]) = example("rwa", |g, wasm, side| {
        let admin = Address::generate(&g.env);
        let manager = Address::generate(&g.env);
        let alice = Address::generate(&g.env);
        let bob = Address::generate(&g.env);
        let policy = Address::generate(&g.env);
        g.register(&policy, &policy_code[side], (&admin, &manager));
        let name = String::from_str(&g.env, "Testnet Participation Unit");
        let ticker = String::from_str(&g.env, "TPU");
        g.register(
            &g.address.clone(),
            wasm,
            (name, ticker, &admin, &manager, &policy, &policy),
        );
        [admin, manager, alice, bob, policy]
    });
    // Keep the same two ledgers. A cross-contract rollback must include the
    // corresponding policy's writes on each side.
    let peer = |g: &Guest| {
        let mut copy = g.clone();
        copy.address = local(g, &contract);
        copy
    };
    let policy = Pair::registered(
        "policy",
        &policy_code[0],
        peer(&token.rust),
        peer(&token.rattle),
    );
    policy.returns("bind_token", (&token.rust.address, &admin), ());
    policy.returns("set_eligibility", (&alice, 1u32, 2_000u64), ());
    policy.returns("set_eligibility", (&bob, 1u32, 2_000u64), ());
    Registry {
        token,
        policy,
        admin,
        manager,
        alice,
        bob,
    }
}

fn issued() -> Registry {
    let r = registry();
    r.token
        .returns("mint", (&r.alice, 1000i128, &r.manager), ());
    assert_eq!(r.token.env().auths()[0].0, r.manager);
    r
}

#[test]
fn a_compliant_transfer_records_the_sender_and_preserves_supply() {
    let Registry {
        token: p,
        policy,
        alice,
        bob,
        ..
    } = issued();
    p.returns(
        "name",
        (),
        String::from_str(p.env(), "Testnet Participation Unit"),
    );
    p.returns("symbol", (), String::from_str(p.env(), "TPU"));
    assert_eq!(
        p.compare("version", ()),
        Err(soroban_sdk::Error::from_contract_error(309))
    );
    p.returns("decimals", (), 7u32);
    assert_eq!(
        p.compare("onchain_id", ()),
        Err(soroban_sdk::Error::from_contract_error(308))
    );
    p.returns("compliance", (), &policy.rust.address);
    p.returns("identity_verifier", (), &policy.rust.address);
    p.returns("transfer", (&alice, &bob, 120i128), ());
    assert_eq!(p.env().auths()[0].0, alice);
    p.returns("balance", (&alice,), 880i128);
    p.returns("balance", (&bob,), 120i128);
    p.returns("total_supply", (), 1000i128);
}

#[test]
fn a_recovery_moves_frozen_balances_and_consumes_the_permission() {
    let Registry {
        token: p,
        policy,
        manager,
        alice,
        bob,
        ..
    } = issued();
    policy.returns("approve_recovery", (&alice, &bob, 1500u64), ());
    policy.returns("recovery_target", (&alice,), Some(bob.clone()));
    p.returns("freeze_partial_tokens", (&alice, 350i128, &manager), ());
    p.returns("unfreeze_partial_tokens", (&alice, 50i128, &manager), ());
    p.returns("set_address_frozen", (&alice, true, &manager), ());
    p.returns("recover_balance", (&alice, &bob, &manager), true);
    policy.returns("recovery_target", (&alice,), None::<Address>);
    p.returns("is_frozen", (&bob,), true);
    p.returns("get_frozen_tokens", (&bob,), 300i128);
    p.returns("get_frozen_tokens", (&alice,), 0i128);
    p.returns("balance", (&bob,), 1000i128);
    p.returns("balance", (&alice,), 0i128);
    p.returns("total_supply", (), 1000i128);
    p.rejects("recover_balance", (&alice, &bob, &manager));
}

#[test]
fn a_restricted_country_rejects_a_batch_even_after_its_first_valid_item() {
    let Registry {
        token: p,
        policy,
        alice,
        bob,
        manager,
        ..
    } = issued();
    policy.returns("set_country", (2u32, true), ());
    policy.returns("set_eligibility", (&bob, 2u32, 1_500u64), ());
    policy.returns("is_eligible", (&bob,), true);
    policy.returns("verify_identity", (&bob,), ());
    policy.returns("set_country", (2u32, false), ());
    policy.returns("is_eligible", (&bob,), false);
    p.rejects(
        "batch_mint",
        (
            vec![p.env(), alice.clone(), bob.clone()],
            vec![p.env(), 12i128, 200],
            &manager,
        ),
    );
    p.returns("balance", (&alice,), 1000i128);
    p.returns("balance", (&bob,), 0i128);
    p.returns("total_supply", (), 1000i128);
}

#[test]
fn a_paused_token_rejects_spending_until_the_admin_reopens_it() {
    let Registry {
        token: p,
        admin,
        alice,
        bob,
        ..
    } = issued();
    p.returns("pause", (&admin,), ());
    p.returns("paused", (), true);
    p.rejects("transfer", (&alice, &bob, 1i128));
    p.returns("unpause", (&admin,), ());
    p.returns("paused", (), false);
    p.returns("transfer", (&alice, &bob, 1i128), ());
}

#[test]
fn member_indexes_remain_consistent_after_role_removal() {
    let Registry {
        token: p,
        manager,
        alice,
        bob,
        ..
    } = issued();
    let lead = Symbol::new(p.env(), "manager");
    let role = Symbol::new(p.env(), "reviewer");
    p.returns("get_role_admin", (&role,), None::<Symbol>);
    p.rejects("grant_role", (&alice, &role, &manager));
    p.returns("set_role_admin", (&role, &lead), ());
    p.returns("get_role_admin", (&role,), Some(lead.clone()));
    p.returns("grant_role", (&alice, &role, &manager), ());
    p.returns("grant_role", (&bob, &role, &manager), ());
    p.returns("has_role", (&alice, &role), Some(0u32));
    p.returns("get_role_member_count", (&role,), 2u32);
    p.returns("get_role_member", (&role, 0u32), &alice);
    p.returns("revoke_role", (&alice, &role, &manager), ());
    p.returns("get_role_member", (&role, 0u32), &bob);
    p.returns("renounce_role", (&role, &bob), ());
    p.returns("has_role", (&bob, &role), None::<u32>);
    p.returns("get_existing_roles", (), vec![p.env(), lead]);
}

#[test]
fn supply_hooks_rollback_a_failed_mint_and_accept_a_full_burn() {
    let Registry {
        token: p,
        manager,
        alice,
        ..
    } = issued();
    p.rejects("mint", (&alice, 10_000_000_000i128, &manager));
    p.returns("balance", (&alice,), 1000i128);
    p.returns("total_supply", (), 1000i128);
    p.returns("burn", (&alice, 1000i128, &manager), ());
    p.returns("total_supply", (), 0i128);
}

#[test]
fn compliance_and_identity_settings_belong_to_the_manager_after_issuance() {
    let Registry {
        token: p,
        policy,
        manager,
        alice,
        admin,
        ..
    } = registry();
    p.rejects("set_compliance", (&policy.rust.address, &admin));
    p.rejects("set_identity_verifier", (&policy.rust.address, &admin));
    p.returns(
        "set_identity_verifier",
        (&policy.rust.address, &manager),
        (),
    );
    p.returns("mint", (&alice, 10i128, &manager), ());
    p.returns("set_compliance", (&policy.rust.address, &manager), ());
    p.returns("compliance", (), &policy.rust.address);
}

#[test]
fn the_new_admin_must_claim_the_role_before_expiry() {
    let Registry {
        token: p,
        admin,
        bob,
        ..
    } = issued();
    p.returns("transfer_admin_role", (&bob, 110u32), ());
    p.returns("get_admin", (), Some(admin));
    p.returns("accept_admin_transfer", (), ());
    assert_eq!(p.env().auths()[0].0, bob);
    p.returns("get_admin", (), Some(bob));
}

#[test]
fn relinquishing_administration_requires_cancelling_an_active_offer_first() {
    let Registry {
        token: p,
        manager,
        bob,
        ..
    } = issued();
    p.returns("transfer_admin_role", (&bob, 110u32), ());
    p.rejects("renounce_admin", ());
    p.returns(
        "renounce_role",
        (Symbol::new(p.env(), "manager"), &manager),
        (),
    );
    p.rejects("renounce_admin", ());
    p.returns("transfer_admin_role", (&bob, 0u32), ());
    p.returns("renounce_admin", (), ());
    p.rejects("accept_admin_transfer", ());
    p.returns("get_admin", (), None::<Address>);
}

#[test]
fn a_revoked_recovery_approval_cannot_move_a_frozen_balance() {
    let Registry {
        token: p,
        policy,
        alice,
        bob,
        manager,
        ..
    } = issued();
    policy.returns("approve_recovery", (&alice, &bob, 1500u64), ());
    policy.returns("cancel_recovery", (&alice,), ());
    p.returns("set_address_frozen", (&alice, true, &manager), ());
    p.rejects("recover_balance", (&alice, &bob, &manager));
    p.returns("balance", (&alice,), 1000i128);
}

#[test]
fn spending_cannot_reuse_an_expired_allowance() {
    let Registry {
        token: p,
        alice,
        bob,
        admin,
        ..
    } = issued();
    p.returns("approve", (&alice, &admin, 100i128, 101u32), ());
    assert_eq!(
        p.compare("transfer_from", (&admin, &alice, &bob, 101i128)),
        Err(soroban_sdk::Error::from_contract_error(101))
    );
    p.returns("allowance", (&alice, &admin), 100i128);
    // A delegate can spend without being enrolled as a holder.
    p.returns("transfer_from", (&admin, &alice, &bob, 60i128), ());
    p.returns("allowance", (&alice, &admin), 40i128);
    advance(&p, 102, 1010);
    p.rejects("transfer_from", (&admin, &alice, &bob, 1i128));
    p.returns("allowance", (&alice, &admin), 0i128);
    p.returns("balance", (&bob,), 60i128);
}

#[test]
fn batch_mint_and_burn_account_for_each_holder_once() {
    let Registry {
        token: p,
        manager,
        alice,
        bob,
        ..
    } = issued();
    let recipients = vec![p.env(), alice.clone(), bob.clone()];
    p.returns(
        "batch_mint",
        (&recipients, vec![p.env(), 50i128, 210], &manager),
        (),
    );
    p.returns("total_supply", (), 1260i128);
    p.returns(
        "batch_burn",
        (&recipients, vec![p.env(), 100i128, 110], &manager),
        (),
    );
    p.returns("total_supply", (), 1050i128);
    p.returns("balance", (&alice,), 950i128);
    p.returns("balance", (&bob,), 100i128);
}

#[test]
fn batch_transfers_apply_repeated_credits_and_roll_back_a_late_rejection() {
    let Registry {
        token: p,
        alice,
        bob,
        ..
    } = issued();
    let e = p.env();
    p.rejects(
        "batch_transfer",
        (
            &alice,
            vec![e, bob.clone(), bob.clone()],
            vec![e, 10i128, 991],
        ),
    );
    p.returns("balance", (&alice,), 1000i128);
    p.returns(
        "batch_transfer",
        (
            &alice,
            vec![
                e,
                bob.clone(),
                bob.clone(),
                bob.clone(),
                bob.clone(),
                bob.clone(),
            ],
            vec![e, 1i128, 2, 3, 4, 5],
        ),
        (),
    );
    p.returns("balance", (&bob,), 15i128);
    p.returns("balance", (&alice,), 985i128);
}

#[test]
fn a_manager_can_force_transfers_from_a_frozen_wallet() {
    let Registry {
        token: p,
        manager,
        alice,
        bob,
        ..
    } = issued();
    p.returns("set_address_frozen", (&alice, true, &manager), ());
    p.rejects("transfer", (&alice, &bob, 1i128));
    p.returns("forced_transfer", (&alice, &bob, 1i128, &manager), ());
    p.returns(
        "batch_forced_transfer",
        (
            vec![p.env(), alice.clone()],
            vec![p.env(), bob.clone()],
            vec![p.env(), 500i128],
            &manager,
        ),
        (),
    );
    assert_eq!(p.env().auths()[0].0, manager);
    p.returns("balance", (&bob,), 501i128);
}

#[test]
fn a_batch_keeps_independent_freeze_and_lock_records() {
    let Registry {
        token: p,
        manager,
        alice,
        bob,
        ..
    } = issued();
    let holders = vec![p.env(), alice.clone(), bob.clone()];
    p.returns("transfer", (&alice, &bob, 100i128), ());
    p.returns(
        "batch_set_address_frozen",
        (&holders, vec![p.env(), false, true], &manager),
        (),
    );
    p.returns("is_frozen", (&alice,), false);
    p.returns("is_frozen", (&bob,), true);
    p.returns(
        "batch_freeze_partial_tokens",
        (&holders, vec![p.env(), 100i128, 80], &manager),
        (),
    );
    p.returns(
        "batch_unfreeze_partial_tokens",
        (&holders, vec![p.env(), 70i128, 20], &manager),
        (),
    );
    p.returns("get_frozen_tokens", (&alice,), 30i128);
    p.returns("get_frozen_tokens", (&bob,), 60i128);
}

#[soroban_sdk::contracttype]
#[derive(Clone)]
struct AccountSnapshot {
    address: Address,
    balance: i128,
    frozen: i128,
}

#[soroban_sdk::contracttype]
#[derive(Clone)]
enum TransferKind {
    Standard,
}

#[test]
fn a_policy_rejects_unsigned_callbacks_and_accepts_the_bound_token_in_recording_mode() {
    let Registry {
        token,
        policy: p,
        alice,
        bob,
        ..
    } = registry();
    let id = &token.rust.address;
    let before = AccountSnapshot {
        address: alice,
        balance: 0,
        frozen: 0,
    };
    let issued = AccountSnapshot {
        balance: 15,
        ..before.clone()
    };
    let to = AccountSnapshot {
        address: bob,
        balance: 0,
        frozen: 0,
    };
    unsigned(&p);
    p.rejects("created", (&before, 15i128, id));
    record_auth(&p);
    p.returns("created", (&before, 15i128, id), ());
    assert_eq!(p.env().auths()[0].0, *id);
    p.returns(
        "transferred",
        (&issued, &to, 5i128, TransferKind::Standard, id),
        (),
    );
    p.returns("destroyed", (&issued, 10i128, id), ());
}

#[test]
fn reaching_the_daily_limit_rolls_back_only_the_excess_payment() {
    let Registry {
        token: p,
        manager,
        alice,
        bob,
        ..
    } = issued();
    p.returns("mint", (&alice, 5_000_000_000i128, &manager), ());
    p.returns("transfer", (&alice, &bob, 5_000_000_000i128), ());
    assert_eq!(
        p.compare("transfer", (&alice, &bob, 1i128)),
        Err(soroban_sdk::Error::from_contract_error(8))
    );
    p.returns("balance", (&alice,), 1000i128);
    p.returns("balance", (&bob,), 5_000_000_000i128);
}

#[test]
fn a_reversible_hold_stops_spending_without_changing_supply() {
    let Registry {
        token: p,
        manager,
        alice,
        bob,
        ..
    } = issued();
    p.returns("freeze_partial_tokens", (&alice, 300i128, &manager), ());
    p.rejects("transfer", (&alice, &bob, 701i128));
    p.returns("transfer", (&alice, &bob, 700i128), ());
    p.returns("balance", (&alice,), 300i128);
    p.returns("unfreeze_partial_tokens", (&alice, 300i128, &manager), ());
    p.returns("transfer", (&alice, &bob, 300i128), ());
    p.returns("balance", (&bob,), 1000i128);
    p.returns("total_supply", (), 1000i128);
}

#[test]
fn an_upgrade_retains_the_existing_issuer_and_version() {
    let Registry {
        token: p, admin, ..
    } = registry();
    for g in [&p.rust, &p.rattle] {
        g.env.as_contract(&g.address, || {
            g.env
                .storage()
                .instance()
                .set(&Symbol::new(&g.env, "IssuerID"), &local(g, &admin));
        });
    }
    p.returns("onchain_id", (), &admin);
    p.returns("version", (), String::from_str(p.env(), "1"));
}

#[test]
fn both_contracts_reject_muxed_recipients_without_a_transfer() {
    use soroban_sdk::{testutils::MuxedAddress as _, MuxedAddress};
    let Registry {
        token: p,
        alice,
        bob,
        ..
    } = issued();
    let recipient = MuxedAddress::new(&bob, 42);
    assert_eq!(
        p.compare("transfer", (&alice, recipient, 25i128)),
        Err(soroban_sdk::Error::from_contract_error(304))
    );
    p.returns("balance", (&alice,), 1000i128);
    p.returns("balance", (&bob,), 0i128);
}

#[test]
fn repeated_batch_mints_and_burns_use_each_preceding_balance() {
    let Registry {
        token: p,
        alice,
        bob,
        manager,
        ..
    } = registry();
    let e = p.env();
    let holders = vec![
        e,
        alice.clone(),
        bob.clone(),
        alice.clone(),
        bob.clone(),
        alice.clone(),
        bob.clone(),
    ];
    p.returns(
        "batch_mint",
        (&holders, vec![e, 20i128, 30, 40, 50, 60, 70], &manager),
        (),
    );
    p.returns("balance", (&alice,), 120i128);
    p.returns("balance", (&bob,), 150i128);
    p.returns("freeze_partial_tokens", (&alice, 117i128, &manager), ());
    p.returns(
        "batch_burn",
        (&holders, vec![e, 1i128, 2, 3, 4, 5, 6], &manager),
        (),
    );
    p.returns("get_frozen_tokens", (&alice,), 111i128);
    p.returns("balance", (&alice,), 111i128);
    p.returns("balance", (&bob,), 138i128);
    p.returns("total_supply", (), 249i128);
}

#[test]
fn a_manager_can_consume_partially_locked_funds_during_a_pause() {
    let Registry {
        token: p,
        admin,
        manager,
        alice,
        bob,
        ..
    } = issued();
    p.returns("freeze_partial_tokens", (&alice, 950i128, &manager), ());
    p.returns("pause", (&bob,), ());
    assert_eq!(p.env().auths()[0].0, admin);
    p.returns("burn", (&alice, 100i128, &manager), ());
    p.returns("get_frozen_tokens", (&alice,), 900i128);
    p.returns("forced_transfer", (&alice, &bob, 35i128, &manager), ());
    p.returns("get_frozen_tokens", (&alice,), 865i128);
    p.returns("balance", (&alice,), 865i128);
    p.returns("balance", (&bob,), 35i128);
}

#[test]
fn the_admin_error_distinguishes_expired_and_evicted_offers() {
    let Registry {
        token: p,
        admin,
        bob,
        ..
    } = registry();
    p.rust.env.ledger().set_min_temp_entry_ttl(6);
    p.rattle.env.ledger().set_min_temp_entry_ttl(6);
    p.returns("transfer_admin_role", (&bob, 102u32), ());
    advance(&p, 103, 1003);
    assert_eq!(
        p.compare("accept_admin_transfer", ()),
        Err(soroban_sdk::Error::from_contract_error(2203))
    );
    advance(&p, 106, 1006);
    assert_eq!(
        p.compare("accept_admin_transfer", ()),
        Err(soroban_sdk::Error::from_contract_error(2200))
    );
    assert_eq!(
        p.compare("transfer_admin_role", (&bob, 0u32)),
        Err(soroban_sdk::Error::from_contract_error(2200))
    );
    p.returns("get_admin", (), Some(admin));
    p.returns("transfer_admin_role", (&bob, 122u32), ());
    advance(&p, 122, 1022);
    p.returns("accept_admin_transfer", (), ());
    p.returns("get_admin", (), Some(bob));
}
