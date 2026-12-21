use super::support::*;
use soroban_sdk::{
    contractclient,
    testutils::{Address as _, Events, Ledger, MockAuth, MockAuthInvoke},
    vec, Address, Env, IntoVal, String, Symbol, Vec,
};

#[contractclient(name = "PolicyClient")]
pub trait Policy {
    fn approve_recovery(e: Env, account: Address, target: Address, until: u64);
    fn cancel_recovery(e: Env, account: Address);
    fn recovery_target(e: Env, account: Address) -> Option<Address>;
    fn set_eligibility(e: Env, account: Address, country: u32, until: u64);
    fn is_eligible(e: Env, account: Address) -> bool;
    fn bind_token(e: Env, token: Address, operator: Address);
    fn set_country(e: Env, country: u32, allowed: bool);
}

#[contractclient(name = "AssetClient")]
pub trait Asset {
    fn get_admin(e: Env) -> Option<Address>;
    fn transfer_admin_role(e: Env, new_admin: Address, live_until_ledger: u32);
    fn accept_admin_transfer(e: Env);
    fn renounce_admin(e: Env);
    fn has_role(e: Env, account: Address, role: Symbol) -> Option<u32>;
    fn get_role_member_count(e: Env, role: Symbol) -> u32;
    fn get_role_member(e: Env, role: Symbol, index: u32) -> Address;
    fn get_existing_roles(e: Env) -> Vec<Symbol>;
    fn get_role_admin(e: Env, role: Symbol) -> Option<Symbol>;
    fn set_role_admin(e: Env, role: Symbol, admin_role: Symbol);
    fn grant_role(e: Env, account: Address, role: Symbol, caller: Address);
    fn revoke_role(e: Env, account: Address, role: Symbol, caller: Address);
    fn renounce_role(e: Env, role: Symbol, caller: Address);
    fn name(e: Env) -> String;
    fn symbol(e: Env) -> String;
    fn decimals(e: Env) -> u32;
    fn version(e: Env) -> String;
    fn onchain_id(e: Env) -> Address;
    fn compliance(e: Env) -> Address;
    fn identity_verifier(e: Env) -> Address;
    fn set_compliance(e: Env, compliance: Address, operator: Address);
    fn set_identity_verifier(e: Env, identity_verifier: Address, operator: Address);
    fn paused(e: Env) -> bool;
    fn pause(e: Env, caller: Address);
    fn unpause(e: Env, caller: Address);
    fn total_supply(e: Env) -> i128;
    fn balance(e: Env, account: Address) -> i128;
    fn is_frozen(e: Env, user_address: Address) -> bool;
    fn get_frozen_tokens(e: Env, user_address: Address) -> i128;
    fn set_address_frozen(e: Env, user_address: Address, freeze: bool, operator: Address);
    fn freeze_partial_tokens(e: Env, user_address: Address, amount: i128, operator: Address);
    fn unfreeze_partial_tokens(e: Env, user_address: Address, amount: i128, operator: Address);
    fn mint(e: Env, to: Address, amount: i128, operator: Address);
    fn burn(e: Env, user_address: Address, amount: i128, operator: Address);
    fn transfer(e: Env, from: Address, to: Address, amount: i128);
    fn forced_transfer(e: Env, from: Address, to: Address, amount: i128, operator: Address);
    fn recover_balance(
        e: Env,
        old_account: Address,
        new_account: Address,
        operator: Address,
    ) -> bool;
    fn allowance(e: Env, owner: Address, spender: Address) -> i128;
    fn approve(e: Env, owner: Address, spender: Address, amount: i128, live_until_ledger: u32);
    fn transfer_from(e: Env, spender: Address, from: Address, to: Address, amount: i128);
    fn batch_mint(e: Env, to_list: Vec<Address>, amounts: Vec<i128>, operator: Address);
    fn batch_burn(e: Env, user_addresses: Vec<Address>, amounts: Vec<i128>, operator: Address);
    fn batch_transfer(e: Env, from: Address, recipients: Vec<Address>, amounts: Vec<i128>);
    fn batch_forced_transfer(
        e: Env,
        from_list: Vec<Address>,
        to_list: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    );
    fn batch_set_address_frozen(
        e: Env,
        user_addresses: Vec<Address>,
        freeze_list: Vec<bool>,
        operator: Address,
    );
    fn batch_freeze_partial_tokens(
        e: Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    );
    fn batch_unfreeze_partial_tokens(
        e: Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    );
}

struct Registry {
    e: Env,
    id: Address,
    manager: Address,
    admin: Address,
    policy: Address,
    alice: Address,
    bob: Address,
}

fn issued() -> Registry {
    let e = environment();
    let manager = Address::generate(&e);
    let admin = Address::generate(&e);
    let policy = policy(&e, &admin, &manager);
    let id = rwa(&e, &admin, &manager, &policy);
    e.mock_all_auths();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let asset = AssetClient::new(&e, &id);
    let verifier = PolicyClient::new(&e, &policy);
    verifier.bind_token(&id, &admin);
    verifier.set_eligibility(&alice, &1, &2_000);
    verifier.set_eligibility(&bob, &1, &2_000);
    asset.mint(&alice, &1_000, &manager);
    Registry {
        e,
        id,
        manager,
        admin,
        policy,
        alice,
        bob,
    }
}

#[test]
fn records_manager_auth_and_preserves_supply_on_transfer() {
    let Registry {
        e,
        id,
        manager,
        alice,
        bob,
        ..
    } = issued();
    assert_eq!(e.auths()[0].0, manager);
    let asset = AssetClient::new(&e, &id);
    assert_eq!(
        asset.name(),
        String::from_str(&e, "Testnet Participation Unit")
    );
    assert_eq!(asset.symbol(), String::from_str(&e, "TPU"));
    assert_eq!(asset.decimals(), 7);
    asset.transfer(&alice, &bob, &120);
    assert_eq!(e.auths()[0].0, alice);
    assert_eq!(e.events().all().filter_by_contract(&id).events().len(), 1);
    assert_eq!(asset.balance(&alice), 880);
    assert_eq!(asset.balance(&bob), 120);
    assert_eq!(asset.total_supply(), 1000);
}

#[test]
fn a_holder_cannot_issue_their_own_units() {
    let Registry {
        e,
        id,
        alice,
        manager,
        ..
    } = issued();
    let asset = AssetClient::new(&e, &id);
    e.mock_auths(&[MockAuth {
        address: &alice,
        invoke: &MockAuthInvoke {
            contract: &id,
            fn_name: "mint",
            args: (alice.clone(), 42_i128, manager.clone()).into_val(&e),
            sub_invokes: &[],
        },
    }]);
    assert!(asset.try_mint(&alice, &42, &manager).is_err());
    assert!(e.events().all().events().is_empty());
    assert_eq!(asset.balance(&alice), 1000);
}

#[test]
fn replacing_manager_changes_the_required_signer() {
    let Registry {
        e,
        id,
        alice,
        bob,
        admin,
        manager,
        ..
    } = issued();
    let asset = AssetClient::new(&e, &id);
    let role = Symbol::new(&e, "manager");
    asset.grant_role(&bob, &role, &admin);
    asset.revoke_role(&manager, &role, &admin);
    assert!(asset.try_burn(&alice, &20, &manager).is_err());
    asset.burn(&alice, &20, &bob);
    assert_eq!(e.auths()[0].0, bob);
    assert_eq!(asset.total_supply(), 980);
}

#[test]
fn partial_freeze_limits_spendable_units() {
    let Registry {
        e,
        id,
        alice,
        bob,
        manager,
        ..
    } = issued();
    let asset = AssetClient::new(&e, &id);
    asset.freeze_partial_tokens(&alice, &400, &manager);
    assert_eq!(asset.get_frozen_tokens(&alice), 400);
    assert!(asset.try_transfer(&alice, &bob, &601).is_err());
    asset.transfer(&alice, &bob, &600);
    assert_eq!(asset.balance(&alice), 400);
    asset.burn(&alice, &1, &manager);
    assert_eq!(asset.balance(&alice), 399);
    assert_eq!(asset.get_frozen_tokens(&alice), 399);
}

#[test]
fn a_manager_can_recover_spendable_units_from_a_frozen_account() {
    let Registry {
        e,
        id,
        alice,
        bob,
        manager,
        ..
    } = issued();
    let asset = AssetClient::new(&e, &id);
    asset.set_address_frozen(&alice, &true, &manager);
    assert!(asset.is_frozen(&alice));
    assert!(asset.try_transfer(&alice, &bob, &5).is_err());
    asset.forced_transfer(&alice, &bob, &5, &manager);
    assert_eq!(e.auths()[0].0, manager);
    assert_eq!(asset.balance(&bob), 5);
}

#[test]
fn expired_recipients_do_not_receive_funds() {
    let Registry {
        e,
        id,
        alice,
        bob,
        policy,
        ..
    } = issued();
    let asset = AssetClient::new(&e, &id);
    let verifier = PolicyClient::new(&e, &policy);
    verifier.set_eligibility(&bob, &1, &1_200);
    e.ledger().set_timestamp(1_200);
    assert!(!verifier.is_eligible(&bob));
    assert!(asset.try_transfer(&alice, &bob, &99).is_err());
    assert_eq!(asset.balance(&alice), 1_000);
}

#[test]
fn pause_blocks_transfers_until_lifted() {
    let Registry {
        e,
        id,
        alice,
        bob,
        admin,
        ..
    } = issued();
    let asset = AssetClient::new(&e, &id);
    asset.pause(&admin);
    assert!(asset.try_transfer(&alice, &bob, &1).is_err());
    asset.unpause(&admin);
    asset.transfer(&alice, &bob, &1);
    assert_eq!(asset.balance(&bob), 1);
}

#[test]
fn spent_allowance_and_expiration_are_per_spender() {
    let Registry {
        e,
        id,
        alice,
        bob,
        policy,
        ..
    } = issued();
    let asset = AssetClient::new(&e, &id);
    let spender = Address::generate(&e);
    PolicyClient::new(&e, &policy).set_eligibility(&spender, &1, &2_000);
    asset.approve(&alice, &spender, &100, &101);
    asset.transfer_from(&spender, &alice, &bob, &60);
    assert_eq!(asset.allowance(&alice, &spender), 40);
    assert!(asset
        .try_transfer_from(&spender, &alice, &bob, &41)
        .is_err());
    e.ledger().set_sequence_number(102);
    assert_eq!(asset.allowance(&alice, &spender), 0);
    assert_eq!(asset.balance(&bob), 60);
}

#[test]
fn country_revocation_blocks_an_otherwise_valid_grant() {
    let Registry {
        e,
        id,
        admin,
        alice,
        bob,
        policy,
        ..
    } = issued();
    let client = AssetClient::new(&e, &id);
    let verifier = PolicyClient::new(&e, &policy);
    verifier.set_country(&1, &false);
    assert_eq!(e.auths()[0].0, admin);
    assert!(!verifier.is_eligible(&alice));
    assert!(client.try_transfer(&alice, &bob, &100).is_err());
    assert_eq!(client.balance(&bob), 0);
}

#[test]
fn a_bound_policy_cannot_be_taken_over_by_another_token() {
    let Registry {
        e, admin, policy, ..
    } = issued();
    let verifier = PolicyClient::new(&e, &policy);
    assert!(verifier
        .try_bind_token(&Address::generate(&e), &admin)
        .is_err());
}

#[test]
fn only_a_manager_can_replace_the_compliance_hook_after_issuance() {
    let Registry {
        e,
        id,
        admin,
        manager,
        policy,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    assert_eq!(
        token.try_version(),
        Err(Ok(soroban_sdk::Error::from_contract_error(309)))
    );
    assert_eq!(
        token.try_onchain_id(),
        Err(Ok(soroban_sdk::Error::from_contract_error(308)))
    );
    assert_eq!(token.compliance(), policy);
    let next = Address::generate(&e);
    assert!(token.try_set_compliance(&next, &admin).is_err());
    assert_eq!(token.compliance(), policy);
    token.set_compliance(&next, &manager);
    assert_eq!(e.auths()[0].0, manager);
    assert_eq!(token.compliance(), next);
}

#[test]
fn replacing_identity_verification_changes_the_eligibility_source() {
    let Registry {
        e,
        id,
        admin,
        manager,
        alice,
        bob,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    let new_policy = policy(&e, &admin, &manager);
    assert!(token
        .try_set_identity_verifier(&new_policy, &admin)
        .is_err());
    token.set_identity_verifier(&new_policy, &manager);
    assert_eq!(token.identity_verifier(), new_policy);
    assert!(token.try_transfer(&alice, &bob, &20).is_err());
    assert_eq!(token.balance(&alice), 1000);
}

#[test]
fn failing_post_mint_hook_rolls_back_both_contracts() {
    let Registry {
        e,
        id,
        manager,
        alice,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    assert!(token.try_mint(&alice, &10_000_000_000, &manager).is_err());
    assert!(e.events().all().events().is_empty());
    assert_eq!(token.balance(&alice), 1000);
    assert_eq!(token.total_supply(), 1000);
    token.burn(&alice, &1000, &manager);
    assert_eq!(token.total_supply(), 0);
}

#[test]
fn daily_limit_rolls_back_the_second_transfer_only() {
    let Registry {
        e,
        id,
        manager,
        alice,
        bob,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    token.mint(&alice, &5_000_000_000, &manager);
    token.transfer(&alice, &bob, &5_000_000_000);
    assert!(token.try_transfer(&alice, &bob, &1).is_err());
    assert_eq!(token.balance(&alice), 1000);
    assert_eq!(token.balance(&bob), 5_000_000_000);
}

#[test]
fn two_phase_admin_transfer_keeps_the_old_admin_until_acceptance() {
    let Registry {
        e, id, admin, bob, ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    token.transfer_admin_role(&bob, &110);
    assert_eq!(token.get_admin(), Some(admin.clone()));
    e.ledger().set_sequence_number(110);
    token.accept_admin_transfer();
    assert_eq!(e.auths()[0].0, bob);
    assert_eq!(token.get_admin(), Some(bob.clone()));
    // The caller argument carries no authority. Only Bob can sign now.
    e.mock_auths(&[MockAuth {
        address: &admin,
        invoke: &MockAuthInvoke {
            contract: &id,
            fn_name: "pause",
            args: (&admin,).into_val(&e),
            sub_invokes: &[],
        },
    }]);
    assert!(token.try_pause(&admin).is_err());
    assert!(!token.paused());
    e.mock_all_auths();
    token.pause(&admin);
    assert_eq!(e.auths()[0].0, bob);
}

#[test]
fn expired_admin_transfers_do_not_change_authority() {
    let Registry {
        e, id, admin, bob, ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    token.transfer_admin_role(&bob, &110);
    e.ledger().set_sequence_number(111);
    assert!(token.try_accept_admin_transfer().is_err());
    assert_eq!(token.get_admin(), Some(admin));
}

#[test]
fn a_role_can_manage_other_roles_only_after_delegation() {
    let Registry {
        e,
        id,
        admin,
        manager,
        alice,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    let lead = Symbol::new(&e, "manager");
    let role = Symbol::new(&e, "reviewer");
    assert_eq!(token.get_role_admin(&role), None);
    assert!(token.try_grant_role(&alice, &role, &manager).is_err());
    token.set_role_admin(&role, &lead);
    assert_eq!(token.get_role_admin(&role), Some(lead.clone()));
    token.grant_role(&alice, &role, &manager);
    assert_eq!(token.has_role(&alice, &role), Some(0));
    assert_eq!(token.get_role_member_count(&role), 1);
    assert_eq!(token.get_role_member(&role, &0), alice);
    token.renounce_role(&role, &alice);
    assert_eq!(token.has_role(&alice, &role), None);
    assert_eq!(token.get_existing_roles(), vec![&e, lead]);
    assert_eq!(token.get_admin(), Some(admin));
}

#[test]
fn an_active_offer_blocks_renunciation_until_the_pending_transfer_is_cancelled() {
    let Registry {
        e,
        id,
        manager,
        bob,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    token.transfer_admin_role(&bob, &110);
    assert!(token.try_renounce_admin().is_err());
    token.renounce_role(&Symbol::new(&e, "manager"), &manager);
    assert!(token.try_renounce_admin().is_err());
    token.transfer_admin_role(&bob, &0);
    token.renounce_admin();
    assert!(token.try_accept_admin_transfer().is_err());
    assert_eq!(token.get_admin(), None);
}

#[test]
fn recovery_copies_the_address_freeze_and_moves_the_partial_lock() {
    let Registry {
        e,
        id,
        alice,
        bob,
        manager,
        policy,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    let verifier = PolicyClient::new(&e, &policy);
    verifier.approve_recovery(&alice, &bob, &1_500);
    token.freeze_partial_tokens(&alice, &350, &manager);
    token.unfreeze_partial_tokens(&alice, &50, &manager);
    token.set_address_frozen(&alice, &true, &manager);
    assert!(token.recover_balance(&alice, &bob, &manager));
    assert!(token.is_frozen(&bob));
    assert_eq!(verifier.recovery_target(&alice), None);
    assert_eq!(token.get_frozen_tokens(&bob), 300);
    assert_eq!(token.get_frozen_tokens(&alice), 0);
    assert_eq!(token.balance(&bob), 1000);
    assert_eq!(token.balance(&alice), 0);
    assert_eq!(token.total_supply(), 1000);
    token.set_address_frozen(&alice, &false, &manager);
    assert!(!token.is_frozen(&alice));
    assert!(token.is_frozen(&bob));
}

#[test]
fn batch_issue_and_burn_preserve_the_sum_of_balances() {
    let Registry {
        e,
        id,
        alice,
        bob,
        manager,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    let recipients = vec![&e, alice.clone(), bob.clone()];
    token.batch_mint(&recipients, &vec![&e, 50, 210], &manager);
    assert_eq!(e.events().all().filter_by_contract(&id).events().len(), 2);
    assert_eq!(token.total_supply(), 1260);
    token.batch_burn(&recipients, &vec![&e, 100, 110], &manager);
    assert_eq!(token.total_supply(), 1050);
    assert_eq!(token.balance(&alice), 950);
    assert_eq!(token.balance(&bob), 100);
}

#[test]
fn batch_freeze_and_unlock_are_keyed_by_account() {
    let Registry {
        e,
        id,
        alice,
        bob,
        manager,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    let holders = vec![&e, alice.clone(), bob.clone()];
    token.transfer(&alice, &bob, &100);
    token.batch_set_address_frozen(&holders, &vec![&e, false, true], &manager);
    assert!(!token.is_frozen(&alice));
    assert!(token.is_frozen(&bob));
    token.batch_freeze_partial_tokens(&holders, &vec![&e, 100, 80], &manager);
    token.batch_unfreeze_partial_tokens(&holders, &vec![&e, 70, 20], &manager);
    assert_eq!(token.get_frozen_tokens(&alice), 30);
    assert_eq!(token.get_frozen_tokens(&bob), 60);
}

#[test]
fn the_second_failure_in_a_batch_reverts_the_first_credit() {
    let Registry {
        e,
        id,
        alice,
        bob,
        manager,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    let recipients = vec![&e, alice.clone(), bob.clone()];
    assert!(token
        .try_batch_mint(&recipients, &vec![&e, 500, 10_000_000_001], &manager)
        .is_err());
    assert!(e.events().all().events().is_empty());
    assert_eq!(token.balance(&alice), 1000);
    assert_eq!(token.total_supply(), 1000);
}

#[test]
fn four_distinct_transfers_are_committed_in_one_call() {
    let Registry {
        e,
        id,
        policy,
        alice,
        bob,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    let verifier = PolicyClient::new(&e, &policy);
    let c = Address::generate(&e);
    let d = Address::generate(&e);
    let f = Address::generate(&e);
    verifier.set_eligibility(&c, &1, &2000);
    verifier.set_eligibility(&d, &1, &2000);
    verifier.set_eligibility(&f, &1, &2000);
    token.batch_transfer(
        &alice,
        &vec![&e, bob, c, d, f.clone()],
        &vec![&e, 10, 20, 30, 40],
    );
    assert_eq!(e.events().all().filter_by_contract(&id).events().len(), 4);
    assert_eq!(token.balance(&alice), 900);
    assert_eq!(token.balance(&f), 40);
}

#[test]
fn a_fifth_recipient_is_checked_by_policy_and_a_late_failure_rolls_back() {
    let Registry {
        e,
        id,
        alice,
        bob,
        policy,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    let fifth = Address::generate(&e);
    let recipients = vec![
        &e,
        bob.clone(),
        bob.clone(),
        bob.clone(),
        bob.clone(),
        fifth.clone(),
    ];
    let amounts = vec![&e, 1i128, 2, 3, 4, 5];
    assert!(token
        .try_batch_transfer(&alice, &recipients, &amounts)
        .is_err());
    assert_eq!(token.balance(&alice), 1000);
    assert_eq!(token.balance(&bob), 0);
    PolicyClient::new(&e, &policy).set_eligibility(&fifth, &1, &2000);
    token.batch_transfer(&alice, &recipients, &amounts);
    assert_eq!(token.balance(&alice), 985);
    assert_eq!(token.balance(&bob), 10);
    assert_eq!(token.balance(&fifth), 5);
}

#[test]
fn repeated_destinations_are_credited_in_order() {
    let Registry {
        e, id, alice, bob, ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    token.batch_transfer(&alice, &vec![&e, bob.clone(), bob.clone()], &vec![&e, 1, 2]);
    assert_eq!(token.balance(&bob), 3);
    assert_eq!(token.balance(&alice), 997);
}

#[test]
fn forced_batches_use_the_manager_instead_of_the_sender() {
    let Registry {
        e,
        id,
        alice,
        bob,
        manager,
        ..
    } = issued();
    let token = AssetClient::new(&e, &id);
    token.set_address_frozen(&alice, &true, &manager);
    token.batch_forced_transfer(
        &vec![&e, alice],
        &vec![&e, bob.clone()],
        &vec![&e, 500],
        &manager,
    );
    assert_eq!(e.auths()[0].0, manager);
    assert_eq!(token.balance(&bob), 500);
}

#[test]
fn a_muxed_recipient_is_rejected_before_the_base_account_can_be_credited() {
    use soroban_sdk::{testutils::MuxedAddress as _, MuxedAddress};
    let Registry {
        e, id, alice, bob, ..
    } = issued();
    let to = MuxedAddress::new(&bob, 42);
    let result = e.try_invoke_contract::<(), soroban_sdk::Error>(
        &id,
        &Symbol::new(&e, "transfer"),
        (&alice, to, 25i128).into_val(&e),
    );
    assert_eq!(
        result,
        Err(Ok(soroban_sdk::Error::from_contract_error(304)))
    );
    let token = AssetClient::new(&e, &id);
    assert_eq!(token.balance(&alice), 1000);
    assert_eq!(token.balance(&bob), 0);
}

#[test]
fn a_vault_holding_participation_units_must_be_eligible_before_issuing_shares() {
    use super::vault::VaultClient;
    let Registry {
        e,
        id,
        policy,
        alice,
        ..
    } = issued();
    let pool = vault(&e, &id);
    let token = AssetClient::new(&e, &id);
    let verifier = PolicyClient::new(&e, &policy);
    let c = VaultClient::new(&e, &pool);
    assert!(c.try_deposit(&250, &alice, &alice, &alice).is_err());
    assert_eq!(token.balance(&alice), 1000);
    assert_eq!(c.total_supply(), 0);
    verifier.set_eligibility(&pool, &1, &2000);
    assert_eq!(c.deposit(&250, &alice, &alice, &alice), 250);
    assert_eq!(token.balance(&alice), 750);
    assert_eq!(token.balance(&pool), 250);
    assert_eq!(c.balance(&alice), 250);
}

#[test]
fn a_revoked_recipient_cannot_redeem_and_a_failed_redemption_restores_shares() {
    use super::vault::VaultClient;
    let Registry {
        e,
        id,
        policy,
        alice,
        bob,
        ..
    } = issued();
    let pool = vault(&e, &id);
    let token = AssetClient::new(&e, &id);
    let verifier = PolicyClient::new(&e, &policy);
    let c = VaultClient::new(&e, &pool);
    verifier.set_eligibility(&pool, &1, &2000);
    c.deposit(&500, &alice, &alice, &alice);
    verifier.set_eligibility(&bob, &1, &0);
    assert!(c.try_redeem(&100, &bob, &alice, &alice).is_err());
    assert_eq!(c.balance(&alice), 500);
    assert_eq!(c.total_assets(), 500);
    assert_eq!(token.balance(&bob), 0);
    assert_eq!(c.redeem(&500, &alice, &alice, &alice), 500);
    assert_eq!(token.balance(&alice), 1000);
    assert_eq!(c.total_supply(), 0);
}

#[test]
fn a_frozen_balance_requires_an_independent_destination_approval() {
    let s = issued();
    let token = AssetClient::new(&s.e, &s.id);
    token.set_address_frozen(&s.alice, &true, &s.manager);
    assert!(token
        .try_recover_balance(&s.alice, &s.bob, &s.manager)
        .is_err());
    assert_eq!(token.balance(&s.alice), 1_000);
    assert_eq!(token.balance(&s.bob), 0);
}

#[test]
fn the_issuer_cannot_grant_a_recovery_in_place_of_the_policy_admin() {
    let s = issued();
    let p = PolicyClient::new(&s.e, &s.policy);
    let grants = [MockAuth {
        address: &s.manager,
        invoke: &MockAuthInvoke {
            contract: &s.policy,
            fn_name: "approve_recovery",
            args: (&s.alice, &s.bob, 1_500u64).into_val(&s.e),
            sub_invokes: &[],
        },
    }];
    s.e.mock_auths(&grants);
    assert!(p.try_approve_recovery(&s.alice, &s.bob, &1_500).is_err());
    assert_eq!(p.recovery_target(&s.alice), None);
}

#[test]
fn a_recovery_grant_cannot_outlive_the_replacement_accounts_eligibility() {
    let s = issued();
    let verifier = PolicyClient::new(&s.e, &s.policy);
    assert!(verifier
        .try_approve_recovery(&s.alice, &s.bob, &2_001)
        .is_err());
    assert_eq!(verifier.recovery_target(&s.alice), None);
}

#[test]
fn a_manager_cannot_substitute_another_eligible_recovery_address() {
    let s = issued();
    let token = AssetClient::new(&s.e, &s.id);
    let verifier = PolicyClient::new(&s.e, &s.policy);
    let other = Address::generate(&s.e);
    verifier.set_eligibility(&other, &1, &2_000);
    verifier.approve_recovery(&s.alice, &s.bob, &1_500);
    token.set_address_frozen(&s.alice, &true, &s.manager);
    assert!(token
        .try_recover_balance(&s.alice, &other, &s.manager)
        .is_err());
    assert_eq!(token.balance(&other), 0);
    assert_eq!(verifier.recovery_target(&s.alice), Some(s.bob));
}

#[test]
fn the_recovery_window_closes_at_the_exact_expiry_timestamp() {
    let s = issued();
    let verifier = PolicyClient::new(&s.e, &s.policy);
    verifier.approve_recovery(&s.alice, &s.bob, &1_500);
    let token = AssetClient::new(&s.e, &s.id);
    token.set_address_frozen(&s.alice, &true, &s.manager);
    s.e.ledger().set_timestamp(1_500);
    assert_eq!(verifier.recovery_target(&s.alice), None);
    assert!(token
        .try_recover_balance(&s.alice, &s.bob, &s.manager)
        .is_err());
    assert_eq!(token.balance(&s.alice), 1_000);
}

#[test]
fn revoking_eligibility_after_granting_recovery_blocks_the_move() {
    let s = issued();
    let verifier = PolicyClient::new(&s.e, &s.policy);
    let token = AssetClient::new(&s.e, &s.id);
    verifier.approve_recovery(&s.alice, &s.bob, &1_500);
    verifier.set_eligibility(&s.bob, &1, &0);
    token.set_address_frozen(&s.alice, &true, &s.manager);
    assert!(token
        .try_recover_balance(&s.alice, &s.bob, &s.manager)
        .is_err());
    assert_eq!(token.balance(&s.alice), 1_000);
    assert_eq!(verifier.recovery_target(&s.alice), Some(s.bob));
}

#[test]
fn recovering_a_large_balance_preserves_the_spent_part_of_the_daily_limit() {
    let s = issued();
    let token = AssetClient::new(&s.e, &s.id);
    let verifier = PolicyClient::new(&s.e, &s.policy);
    let replacement = Address::generate(&s.e);
    verifier.set_eligibility(&replacement, &1, &2_000);
    token.mint(&s.alice, &9_000_000_000, &s.manager);
    token.transfer(&s.alice, &s.bob, &3_000_000_000);
    token.set_address_frozen(&s.alice, &true, &s.manager);
    verifier.approve_recovery(&s.alice, &replacement, &1_500);
    assert!(token.recover_balance(&s.alice, &replacement, &s.manager));
    assert_eq!(token.balance(&replacement), 6_000_001_000);
    token.set_address_frozen(&replacement, &false, &s.manager);
    assert!(token
        .try_transfer(&replacement, &s.bob, &2_000_000_001)
        .is_err());
    token.transfer(&replacement, &s.bob, &2_000_000_000);
    assert_eq!(token.balance(&s.bob), 5_000_000_000);
}
