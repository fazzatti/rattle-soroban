//! RWA limits and authorization exercised against the pinned issuer.
use super::super::super::rwa::PolicyClient;
use super::*;
use soroban_sdk::vec;
use soroban_sdk::{
    testutils::{Ledger, MuxedAddress as _},
    MuxedAddress,
};

struct Token<'a> {
    pair: Pair<'a>,
    policy: Address,
    admin: Address,
    manager: Address,
    alice: Address,
    bob: Address,
}

fn registry(e: &Env) -> Token<'_> {
    let other = setup();
    let accounts: [Address; 4] = std::array::from_fn(|_| Address::generate(e));
    let peers: [Address; 4] = std::array::from_fn(|_| Address::generate(&other));
    assert_eq!(accounts, peers);
    let [admin, manager, alice, bob] = accounts;
    let a = policy(e, &admin, &manager);
    let b = other.register(RUST_POLICY.as_slice(), (&peers[0], &peers[1]));
    assert_eq!(a, b);
    let init = (
        Text::from_str(e, "Unit"),
        Text::from_str(e, "UNT"),
        &admin,
        &manager,
        &a,
        &a,
    );
    let pair = Pair::new(e, other, "rwa_token_example", RWA.as_slice(), init, 47);
    let left = PolicyClient::new(e, &a);
    let right = PolicyClient::new(&pair.other, &b);
    left.bind_token(&pair.native, &admin);
    right.bind_token(&pair.target, &peers[0]);
    left.set_eligibility(&alice, &1, &2000);
    right.set_eligibility(&peers[2], &1, &2000);
    left.set_eligibility(&bob, &1, &2000);
    right.set_eligibility(&peers[3], &1, &2000);
    Token {
        pair,
        policy: a,
        admin,
        manager,
        alice,
        bob,
    }
}

fn authorize_recovery(pair: &Pair<'_>, policy: &Address, old: &Address, new: &Address) {
    PolicyClient::new(pair.e, policy).approve_recovery(old, new, &1500);
    let e = &pair.other;
    PolicyClient::new(e, &other_address(e, policy)).approve_recovery(
        &other_address(e, old),
        &other_address(e, new),
        &1500,
    );
}

#[test]
fn policy_changes_require_the_manager_even_after_issuance() {
    let e = setup();
    let Token {
        mut pair,
        admin,
        manager,
        alice,
        bob,
        policy,
    } = registry(&e);
    pair.expect("mint", (&alice, 20i128, &manager), ());
    pair.fails("set_compliance", (&bob, &admin), 2000);
    pair.fails("set_identity_verifier", (&bob, &admin), 2000);
    pair.expect("compliance", (), &policy);
    pair.expect("identity_verifier", (), &policy);
    pair.expect("set_compliance", (&bob, &manager), ());
    pair.expect("set_identity_verifier", (&alice, &manager), ());
    pair.expect("compliance", (), &bob);
    pair.expect("identity_verifier", (), &alice);
    pair.expect("total_supply", (), 20i128);
}

#[test]
fn pausing_requires_the_stored_admin_even_with_a_different_caller_argument() {
    let e = setup();
    let Token {
        mut pair,
        admin,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("pause", (&alice,), ());
    assert_eq!(e.auths()[0].0, admin);
    pair.fails("pause", (&alice,), 1000);
    pair.fails("transfer", (&alice, &bob, 1i128), 1000);
    pair.expect("unpause", (&bob,), ());
    assert_eq!(e.auths()[0].0, admin);
    pair.fails("unpause", (&bob,), 1001);
}

#[test]
fn a_pending_admin_offer_blocks_renunciation_until_explicit_cancellation() {
    let e = setup();
    let Token {
        mut pair,
        alice,
        bob,
        manager,
        ..
    } = registry(&e);
    pair.fails("accept_admin_transfer", (), 2200);
    pair.fails("transfer_admin_role", (&bob, 0u32), 2200);
    pair.fails("transfer_admin_role", (&bob, u32::MAX), 2201);
    pair.fails("transfer_admin_role", (&bob, 99u32), 2201);
    pair.expect("transfer_admin_role", (&bob, 100u32), ());
    pair.fails("transfer_admin_role", (&alice, 0u32), 2202);
    pair.fails("renounce_admin", (), 2009);
    pair.expect("transfer_admin_role", (&bob, 0u32), ());
    pair.expect("renounce_admin", (), ());
    pair.expect("get_admin", (), None::<Address>);
    pair.expect(
        "has_role",
        (&manager, Symbol::new(&e, "manager")),
        Some(0u32),
    );
    pair.fails("accept_admin_transfer", (), 2001);
    pair.fails("pause", (&alice,), 2001);
}

#[test]
fn an_expired_offer_cannot_be_claimed_and_no_longer_blocks_renunciation() {
    let e = setup();
    let Token {
        mut pair,
        admin,
        bob,
        ..
    } = registry(&e);
    pair.expect("transfer_admin_role", (&bob, 110u32), ());
    e.ledger().set_sequence_number(111);
    pair.other.ledger().set_sequence_number(111);
    pair.fails("accept_admin_transfer", (), 2203);
    pair.expect("get_admin", (), Some(admin));
    pair.expect("renounce_admin", (), ());
    pair.expect("get_admin", (), None::<Address>);
}

#[test]
fn duplicate_grants_and_swapping_out_a_member_preserve_public_indices() {
    let e = setup();
    let Token {
        mut pair,
        admin,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    let role = Symbol::new(&e, "reviewer");
    pair.fails("grant_role", (&alice, &role, &manager), 2000);
    pair.expect("set_role_admin", (&role, &role), ());
    pair.expect("set_role_admin", (&role, Symbol::new(&e, "manager")), ());
    pair.expect("grant_role", (&alice, &role, &manager), ());
    pair.expect("grant_role", (&bob, &role, &manager), ());
    pair.expect("grant_role", (&admin, &role, &manager), ());
    pair.expect("grant_role", (&admin, &role, &manager), ());
    pair.expect("get_role_member_count", (&role,), 3u32);
    pair.expect("revoke_role", (&alice, &role, &manager), ());
    pair.expect("get_role_member", (&role, 0u32), &admin);
    pair.expect("get_role_member", (&role, 1u32), &bob);
    pair.expect("has_role", (&admin, &role), Some(0u32));
    pair.fails("get_role_member", (&role, 2u32), 2002);
    pair.fails("revoke_role", (&alice, &role, &manager), 2007);
    pair.fails("renounce_role", (&role, &alice), 2007);
}

#[test]
fn muxed_recipients_are_rejected_before_sender_authorization() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 1000i128, &manager), ());
    pair.fails(
        "transfer",
        (&alice, MuxedAddress::new(&bob, 42), 25i128),
        304,
    );
    pair.expect("balance", (&alice,), 1000i128);
    pair.expect("balance", (&bob,), 0i128);
}

#[test]
fn administrative_burn_and_force_release_the_shortfall_during_a_pause() {
    let e = setup();
    let Token {
        mut pair,
        admin,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 1000i128, &manager), ());
    pair.expect("freeze_partial_tokens", (&alice, 900i128, &manager), ());
    pair.fails("transfer", (&alice, &bob, 101i128), 303);
    pair.expect("set_address_frozen", (&alice, true, &manager), ());
    pair.fails("transfer", (&alice, &bob, 1i128), 302);
    pair.expect("pause", (&admin,), ());
    pair.expect("burn", (&alice, 125i128, &manager), ());
    pair.expect("get_frozen_tokens", (&alice,), 875i128);
    pair.expect("forced_transfer", (&alice, &bob, 25i128, &manager), ());
    pair.expect("get_frozen_tokens", (&alice,), 850i128);
    pair.expect("balance", (&alice,), 850i128);
    pair.expect("balance", (&bob,), 25i128);
    pair.expect("total_supply", (), 875i128);
}

#[test]
fn recovery_combines_existing_balances_and_locks_without_a_freeze_requirement() {
    let e = setup();
    let Token {
        mut pair,
        policy,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 1000i128, &manager), ());
    pair.expect("mint", (&bob, 100i128, &manager), ());
    pair.expect("freeze_partial_tokens", (&alice, 400i128, &manager), ());
    pair.expect("freeze_partial_tokens", (&bob, 80i128, &manager), ());
    pair.fails("recover_balance", (&alice, &bob, &manager), 313);
    authorize_recovery(&pair, &policy, &alice, &bob);
    pair.expect("recover_balance", (&alice, &bob, &manager), true);
    pair.expect("is_frozen", (&bob,), false);
    pair.expect("balance", (&bob,), 1100i128);
    pair.expect("get_frozen_tokens", (&bob,), 480i128);
    pair.expect("get_frozen_tokens", (&alice,), 0i128);
    pair.expect("balance", (&alice,), 0i128);
    pair.expect("total_supply", (), 1100i128);
    pair.fails("recover_balance", (&alice, &bob, &manager), 313);
    pair.expect("mint", (&alice, 5i128, &manager), ());
}

#[test]
fn recovering_an_empty_frozen_account_copies_only_the_freeze() {
    let e = setup();
    let Token {
        mut pair,
        policy,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("set_address_frozen", (&alice, true, &manager), ());
    authorize_recovery(&pair, &policy, &alice, &bob);
    pair.expect("recover_balance", (&alice, &bob, &manager), false);
    pair.expect("is_frozen", (&bob,), true);
    pair.expect("balance", (&bob,), 0i128);
    pair.expect("set_address_frozen", (&alice, false, &manager), ());
    pair.expect("is_frozen", (&alice,), false);
}

#[test]
fn six_ordered_credits_and_debits_can_revisit_the_same_account() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    let users = vec![
        &e,
        alice.clone(),
        alice.clone(),
        bob.clone(),
        bob.clone(),
        alice.clone(),
        bob.clone(),
    ];
    let units = vec![&e, 10i128, 20, 30, 40, 50, 60];
    pair.expect("batch_mint", (&users, &units, &manager), ());
    pair.expect("balance", (&alice,), 80i128);
    pair.expect("balance", (&bob,), 130i128);
    let recipients = vec![
        &e,
        bob.clone(),
        bob.clone(),
        bob.clone(),
        bob.clone(),
        bob.clone(),
        bob.clone(),
    ];
    pair.expect(
        "batch_transfer",
        (&alice, &recipients, vec![&e, 1i128, 2, 3, 4, 5, 6]),
        (),
    );
    pair.expect("balance", (&alice,), 59i128);
    pair.expect("balance", (&bob,), 151i128);
    pair.expect(
        "batch_burn",
        (&users, vec![&e, 1i128, 2, 3, 4, 5, 6], &manager),
        (),
    );
    pair.expect("balance", (&alice,), 51i128);
    pair.expect("balance", (&bob,), 138i128);
    pair.expect("total_supply", (), 189i128);
}

#[test]
fn unequal_vectors_and_a_late_insufficient_balance_roll_back_the_whole_batch() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 20i128, &manager), ());
    pair.fails(
        "batch_mint",
        (vec![&e, bob.clone()], Vec::<i128>::new(&e), &manager),
        314,
    );
    let recipients = vec![
        &e,
        bob.clone(),
        bob.clone(),
        bob.clone(),
        bob.clone(),
        bob.clone(),
    ];
    pair.fails(
        "batch_transfer",
        (&alice, &recipients, vec![&e, 1i128, 2, 3, 4, 11]),
        303,
    );
    pair.expect("balance", (&alice,), 20i128);
    pair.expect("balance", (&bob,), 0i128);
    pair.expect("total_supply", (), 20i128);
}

#[test]
fn empty_batches_still_check_caller_and_sender_policy() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        admin,
        ..
    } = registry(&e);
    let holders = Vec::<Address>::new(&e);
    let amounts = Vec::<i128>::new(&e);
    pair.fails("batch_mint", (&holders, &amounts, &alice), 2000);
    pair.expect("batch_mint", (&holders, &amounts, &manager), ());
    pair.expect("batch_transfer", (&alice, &holders, &amounts), ());
    pair.expect("pause", (&admin,), ());
    pair.fails("batch_transfer", (&alice, &holders, &amounts), 1000);
    pair.expect("batch_burn", (&holders, &amounts, &manager), ());
}

#[test]
fn overlapping_forced_transfers_use_the_balance_from_the_previous_item() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    let holders = vec![&e, alice.clone(), alice.clone()];
    pair.expect("mint", (&alice, 100i128, &manager), ());
    pair.expect(
        "batch_set_address_frozen",
        (&holders, vec![&e, true, false], &manager),
        (),
    );
    pair.expect("is_frozen", (&alice,), false);
    pair.expect(
        "batch_freeze_partial_tokens",
        (&holders, vec![&e, 80i128, 15], &manager),
        (),
    );
    pair.expect(
        "batch_unfreeze_partial_tokens",
        (&holders, vec![&e, 10i128, 5], &manager),
        (),
    );
    pair.expect("get_frozen_tokens", (&alice,), 80i128);
    pair.expect(
        "batch_forced_transfer",
        (
            vec![&e, alice.clone(), bob.clone()],
            vec![&e, bob.clone(), alice.clone()],
            vec![&e, 50i128, 30],
            &manager,
        ),
        (),
    );
    pair.expect("balance", (&alice,), 80i128);
    pair.expect("balance", (&bob,), 20i128);
    pair.expect("get_frozen_tokens", (&alice,), 50i128);
}

#[test]
fn approvals_use_token_expiry_rules_and_check_sender_and_receiver_at_spend_time() {
    let e = setup();
    let Token {
        mut pair,
        admin,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 100i128, &manager), ());
    pair.expect("pause", (&admin,), ());
    pair.expect("approve", (&alice, &manager, 20i128, 101u32), ());
    pair.fails("approve", (&alice, &manager, 20i128, u32::MAX), 102);
    pair.fails("transfer_from", (&manager, &alice, &bob, 20i128), 1000);
    pair.expect("unpause", (&admin,), ());
    pair.fails("transfer_from", (&manager, &alice, &bob, 21i128), 101);
    pair.expect("transfer_from", (&manager, &alice, &bob, 20i128), ());
    pair.expect("allowance", (&alice, &manager), 0i128);
    pair.expect("balance", (&bob,), 20i128);
}

#[test]
fn physical_expiry_of_pending_admin_state_means_no_transfer() {
    let e = setup();
    let Token { mut pair, bob, .. } = registry(&e);
    e.ledger().set_min_temp_entry_ttl(2);
    pair.other.ledger().set_min_temp_entry_ttl(2);
    pair.expect("transfer_admin_role", (&bob, 104u32), ());
    e.ledger().set_sequence_number(105);
    pair.other.ledger().set_sequence_number(105);
    pair.fails("accept_admin_transfer", (), 2200);
    pair.fails("transfer_admin_role", (&bob, 0u32), 2200);
    pair.expect("renounce_admin", (), ());
}

#[test]
fn an_unsigned_issuer_cannot_create_freeze_or_move_units() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        bob,
        admin,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 100i128, &manager), ());
    pair.unsigned("mint", (&bob, 5i128, &manager));
    pair.unsigned("pause", (&admin,));
    pair.unsigned("set_address_frozen", (&alice, true, &manager));
    pair.unsigned("forced_transfer", (&alice, &bob, 1i128, &manager));
    pair.unsigned("transfer", (&alice, &bob, 1i128));
    pair.unsigned("set_compliance", (&bob, &manager));
    pair.unsigned(
        "batch_transfer",
        (&alice, Vec::<Address>::new(&e), Vec::<i128>::new(&e)),
    );
    pair.expect("balance", (&alice,), 100i128);
    pair.expect("balance", (&bob,), 0i128);
    pair.expect("is_frozen", (&alice,), false);
    pair.expect("paused", (), false);
}

#[test]
fn negative_issuance_transfers_and_holds_reject_without_a_partial_effect() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 100i128, &manager), ());
    pair.fails("mint", (&alice, -1i128, &manager), 103);
    pair.fails("burn", (&alice, -1i128, &manager), 103);
    pair.fails("transfer", (&alice, &bob, -1i128), 103);
    pair.fails("forced_transfer", (&alice, &bob, -1i128, &manager), 103);
    pair.fails("transfer_from", (&manager, &alice, &bob, -1i128), 103);
    pair.fails("approve", (&alice, &manager, -1i128, 120u32), 103);
    pair.fails("freeze_partial_tokens", (&alice, -1i128, &manager), 301);
    pair.fails("unfreeze_partial_tokens", (&alice, -1i128, &manager), 301);
    pair.fails("unfreeze_partial_tokens", (&alice, 1i128, &manager), 303);
    pair.fails("freeze_partial_tokens", (&alice, 101i128, &manager), 300);
    pair.fails("burn", (&alice, 101i128, &manager), 300);
    pair.fails("forced_transfer", (&alice, &bob, 101i128, &manager), 300);
    pair.expect("total_supply", (), 100i128);
    pair.expect("balance", (&alice,), 100i128);
    pair.expect("balance", (&bob,), 0i128);
}

#[test]
fn compliance_rejection_preserves_supply_and_approval_after_a_balance_change() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 10_000_000_000i128, &manager), ());
    pair.fails("mint", (&alice, 1i128, &manager), 6);
    pair.expect("approve", (&alice, &manager, 5_000_000_001i128, 120u32), ());
    pair.expect(
        "transfer_from",
        (&manager, &alice, &bob, 5_000_000_000i128),
        (),
    );
    pair.fails("transfer_from", (&manager, &alice, &bob, 1i128), 8);
    pair.expect("balance", (&alice,), 5_000_000_000i128);
    pair.expect("balance", (&bob,), 5_000_000_000i128);
    pair.expect("allowance", (&alice, &manager), 1i128);
    pair.expect("total_supply", (), 10_000_000_000i128);
}

#[test]
fn compliance_rejects_zero_values_after_the_token_checks_authority() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        bob,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 10i128, &manager), ());
    pair.fails("mint", (&alice, 0i128, &manager), 5);
    pair.fails("burn", (&alice, 0i128, &manager), 5);
    pair.fails("transfer", (&alice, &bob, 0i128), 5);
    pair.fails("transfer_from", (&manager, &alice, &bob, 0i128), 5);
    pair.fails("forced_transfer", (&alice, &bob, 0i128, &manager), 5);
    pair.expect("balance", (&alice,), 10i128);
    pair.expect("total_supply", (), 10i128);
}

#[test]
fn transfer_to_self_keeps_units_and_consumes_the_delegated_limit() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 100i128, &manager), ());
    pair.expect("transfer", (&alice, &alice, 50i128), ());
    pair.expect("approve", (&alice, &manager, 25i128, 110u32), ());
    pair.expect("transfer_from", (&manager, &alice, &alice, 20i128), ());
    pair.expect("balance", (&alice,), 100i128);
    pair.expect("allowance", (&alice, &manager), 5i128);
    pair.expect("total_supply", (), 100i128);
}

#[test]
fn a_regulated_balance_read_refreshes_its_lifetime() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 20i128, &manager), ());
    pair.expect("balance", (&alice,), 20i128);
    pair.check_ttl("Balance", "Balance", &alice, 518_400);
}

#[test]
fn a_freeze_query_refreshes_the_lifetime_of_the_freeze() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        ..
    } = registry(&e);
    pair.expect("set_address_frozen", (&alice, true, &manager), ());
    pair.expect("is_frozen", (&alice,), true);
    pair.check_ttl("Frozen", "AddressFrozen", &alice, 518_400);
}

#[test]
fn a_partial_hold_refreshes_its_lifetime_when_read() {
    let e = setup();
    let Token {
        mut pair,
        manager,
        alice,
        ..
    } = registry(&e);
    pair.expect("mint", (&alice, 20i128, &manager), ());
    pair.expect("freeze_partial_tokens", (&alice, 12i128, &manager), ());
    pair.expect("get_frozen_tokens", (&alice,), 12i128);
    pair.check_ttl("Locked", "FrozenTokens", &alice, 518_400);
}

#[test]
fn a_role_count_uses_the_longer_membership_lifetime() {
    let e = setup();
    let Token { mut pair, .. } = registry(&e);
    let role = Symbol::new(&e, "manager");
    pair.expect("get_role_member_count", (&role,), 1u32);
    pair.check_ttl("Members", "RoleAccountsCount", &role, 1_555_200);
}

#[test]
fn the_role_admin_mapping_uses_the_same_lifetime_as_its_members() {
    let e = setup();
    let Token { mut pair, .. } = registry(&e);
    let role = Symbol::new(&e, "auditor");
    let lead = Symbol::new(&e, "manager");
    pair.expect("set_role_admin", (&role, &lead), ());
    pair.expect("get_role_admin", (&role,), Some(lead));
    pair.check_ttl("RoleAdmin", "RoleAdmin", &role, 1_555_200);
}

#[test]
fn mixed_history_keeps_holds_within_balances_and_accounts_for_every_unit() {
    for seed in 156..172 {
        let e = setup();
        let Token {
            mut pair,
            manager,
            admin,
            alice,
            bob,
            ..
        } = registry(&e);
        pair.expect("mint", (&alice, 130i128, &manager), ());
        pair.expect("mint", (&bob, 64i128, &manager), ());
        let mut history = History::new(seed);
        for step in 0..48 {
            let ledger = history.advance(&pair, step);
            let from = history.pick(&[&alice, &bob]);
            let to = history.pick(&[&alice, &bob]);
            let spender = history.pick(&[&admin, &manager, &alice, &bob]);
            let amount = history.pick(&[0i128, 1, 3, 6, 11, 19, 20, -3, 49, 73, 100, 130, 200]);
            let until = history.deadline(ledger);
            let result = match history.index(21) {
                0 | 1 => pair.compare("mint", (to, amount, &manager)),
                2 => pair.compare("burn", (from, amount, &manager)),
                3 | 4 => pair.compare("freeze_partial_tokens", (from, amount, &manager)),
                5 => pair.compare("unfreeze_partial_tokens", (from, amount, &manager)),
                6 => pair.compare(
                    "set_address_frozen",
                    (from, history.pick(&[false, true]), &manager),
                ),
                7..=9 => pair.compare("transfer", (from, to, amount)),
                10 | 11 => pair.compare("forced_transfer", (from, to, amount, &manager)),
                12 | 13 => pair.compare("transfer_from", (spender, from, to, amount)),
                14 | 15 => pair.compare("approve", (from, spender, amount, until)),
                16 => pair.compare("pause", (from,)),
                17 | 18 => pair.compare("unpause", (from,)),
                19 => pair.compare("allowance", (from, spender)),
                _ => pair.compare("is_frozen", (from,)),
            };
            history.record(result);
            if step % 16 == 15 {
                let mut supply = 0i128;
                for account in [&alice, &bob] {
                    let balance =
                        i128::try_from(pair.compare("balance", (account,)).unwrap()).unwrap();
                    let held =
                        i128::try_from(pair.compare("get_frozen_tokens", (account,)).unwrap())
                            .unwrap();
                    assert!((0..=balance).contains(&held));
                    supply += balance;
                }
                pair.expect("total_supply", (), supply);
            }
        }
        history.finish();
    }
}
