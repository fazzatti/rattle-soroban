use super::Pair;
use soroban_sdk::{
    testutils::{Address as _, IssuerFlags, Ledger},
    token::{StellarAssetClient, TokenClient},
    xdr::ScVal,
    Address, Env, IntoVal, TryFromVal, Val,
};

fn setup() -> (Pair, [Address; 5]) {
    fn accounts(e: &Env) -> [Address; 5] {
        let admin = Address::generate(e);
        let from = Address::generate(e);
        let to = Address::generate(e);
        let operator = Address::generate(e);
        let sac = e.register_stellar_asset_contract_v2(admin.clone());
        sac.issuer().set_flag(IssuerFlags::RevocableFlag);
        sac.issuer().set_flag(IssuerFlags::ClawbackEnabledFlag);
        let asset = sac.address();
        e.mock_all_auths();
        StellarAssetClient::new(e, &asset).mint(&from, &500);
        [asset, admin, from, to, operator]
    }
    let p = Pair::new("tokens");
    let user = accounts(p.env());
    assert_eq!(user, accounts(&p.rattle.env));
    (p, user)
}

#[test]
fn borrowed_client_retains_the_target_across_both_accounts_and_a_transfer() {
    let (p, [asset, _, alice, bob, _]) = setup();
    p.returns("balances", (&asset, &alice, &bob), (500i128, 0i128));
    assert!(p.env().auths().is_empty());
    p.returns("send", (&asset, &alice, &bob, 170i128), ());
    p.returns("balances", (&asset, &bob, &alice), (170i128, 330i128));
    assert!(p.env().auths().is_empty());
    p.returns("balances", (&asset, &alice, &alice), (330i128, 330i128));
    p.rejects("balances", (&alice, &alice, &bob));
}

// Query the asset directly only after comparing both histories. An extra
// reference call before the comparison would add a one-sided auth record.
fn wire(p: &Pair, value: impl IntoVal<Env, Val>) -> ScVal {
    ScVal::try_from_val(p.env(), &value.into_val(p.env())).unwrap()
}

#[test]
fn metadata_matches_the_native_asset() {
    let (p, [a, ..]) = setup();
    let result = p.compare("metadata", (&a,)).unwrap();
    let t = TokenClient::new(p.env(), &a);
    assert_eq!(result, wire(&p, (t.name(), t.symbol(), 7u32)));
}

#[test]
fn normal_transfer_records_nested_auth_and_debits_only_the_sender() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("send", (&a, &u, &v, 53i128), ());
    assert_eq!(p.env().auths()[0].1.sub_invocations.len(), 1);
    p.returns("lookup", (&a, &u, &s), (447i128, 0i128));
    p.returns("lookup", (&a, &v, &s), (53i128, 0i128));
}

#[test]
fn a_recoverable_payment_does_not_hide_missing_outer_authorization() {
    let (p, [a, _, u, v, s]) = setup();
    p.env().set_auths(&[]);
    p.rattle.env.set_auths(&[]);
    p.rejects("attempt", (&a, &u, &v, 1i128));
    p.returns("lookup", (&a, &u, &s), (500i128, 0i128));
}

#[test]
fn a_recoverable_payment_can_be_retried_after_an_insufficient_balance() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("attempt", (&a, &u, &v, 501i128), false);
    p.returns("lookup", (&a, &v, &s), (0i128, 0i128));
    p.returns("attempt", (&a, &u, &v, 500i128), true);
    p.returns("lookup", (&a, &v, &s), (500i128, 0i128));
}

#[test]
fn delegated_transfer_and_burn_share_the_same_allowance() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("approve", (&a, &u, &s, 70i128, 120u32), ());
    p.returns("pay", (&a, &s, &u, &v, 40i128), ());
    p.rejects("retire", (&a, &s, &u, 31i128));
    p.returns("lookup", (&a, &u, &s), (460i128, 30i128));
    p.returns("retire", (&a, &s, &u, 30i128), ());
    p.returns("lookup", (&a, &u, &s), (430i128, 0i128));
}

#[test]
fn a_grant_is_usable_through_its_last_ledger() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("approve", (&a, &u, &s, 80i128, 100u32), ());
    p.returns("pay", (&a, &s, &u, &v, 30i128), ());
    p.env().ledger().set_sequence_number(101);
    p.rattle.env.ledger().set_sequence_number(101);
    p.rejects("pay", (&a, &s, &u, &v, 20i128));
    p.returns("lookup", (&a, &u, &s), (470i128, 0i128));
}

#[test]
fn freezing_an_account_blocks_both_normal_and_recoverable_transfers() {
    let (p, [a, admin, u, v, _]) = setup();
    p.returns("authorize", (&a, &admin, &u, false), ());
    p.returns("policy", (&a, &u), (&admin, false));
    p.rejects("send", (&a, &u, &v, 1i128));
    p.returns("attempt", (&a, &u, &v, 1i128), false);
    p.returns("authorize", (&a, &admin, &u, true), ());
    p.returns("send", (&a, &u, &v, 1i128), ());
}

#[test]
fn the_previous_admin_cannot_issue_after_rotation() {
    let (p, [a, admin, u, v, s]) = setup();
    p.returns("rotate", (&a, &admin, &v), ());
    p.returns("policy", (&a, &u), (&v, true));
    p.rejects("issue", (&a, &admin, &u, 25i128));
    p.returns("issue", (&a, &v, &u, 25i128), ());
    p.returns("lookup", (&a, &u, &s), (525i128, 0i128));
}

#[test]
fn owner_burn_and_issuer_clawback_have_distinct_authorizers() {
    let (p, [a, admin, u, _, s]) = setup();
    p.returns("burn", (&a, &u, 15i128), ());
    assert_eq!(p.env().auths()[0].0, u);
    p.returns("recover", (&a, &admin, &u, 20i128), ());
    assert_eq!(p.env().auths()[0].0, admin);
    p.returns("lookup", (&a, &u, &s), (465i128, 0i128));
}

#[test]
fn preparing_a_contract_address_is_a_no_op() {
    let (p, [a, _, _, v, s]) = setup();
    p.returns("prepare", (&a, &v), ());
    p.returns("prepare", (&a, &v), ());
    p.returns("lookup", (&a, &v, &s), (0i128, 0i128));
}

#[test]
fn the_asset_client_reports_the_same_native_metadata() {
    let (p, [a, ..]) = setup();
    let result = p.compare("asset_metadata", (&a,)).unwrap();
    let expected = TokenClient::new(p.env(), &a);
    assert_eq!(result, wire(&p, (expected.name(), expected.symbol(), 7u32)));
}

#[test]
fn an_asset_transfer_records_the_full_authorization_tree() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("asset_send", (&a, &u, &v, 499i128), ());
    assert_eq!(p.env().auths()[0].1.sub_invocations.len(), 1);
    p.returns("asset_lookup", (&a, &u, &s), (1i128, 0i128));
    p.returns("asset_lookup", (&a, &v, &s), (499i128, 0i128));
}

#[test]
fn withdrawing_an_asset_allowance_invalidates_the_next_payment() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("asset_approve", (&a, &u, &s, 75i128, 100u32), ());
    p.returns("asset_pay", (&a, &s, &u, &v, 11i128), ());
    p.returns("asset_approve", (&a, &u, &s, 0i128, 100u32), ());
    p.rejects("asset_pay", (&a, &s, &u, &v, 1i128));
    p.returns("asset_lookup", (&a, &u, &s), (489i128, 0i128));
}

#[test]
fn asset_clients_distinguish_owner_and_delegated_burns() {
    let (p, [a, _, u, _, s]) = setup();
    p.returns("asset_approve", (&a, &u, &s, 77i128, 150u32), ());
    p.returns("asset_burn", (&a, &u, 23i128), ());
    assert_eq!(p.env().auths()[0].0, u);
    p.returns("asset_retire", (&a, &s, &u, 13i128), ());
    assert_eq!(p.env().auths()[0].0, s);
    p.returns("asset_lookup", (&a, &u, &s), (464i128, 64i128));
}

#[test]
fn a_fallible_token_read_keeps_the_returned_metadata() {
    let (p, [a, ..]) = setup();
    let name = p.compare("maybe_name", (&a,)).unwrap();
    let symbol = p.compare("maybe_symbol", (&a,)).unwrap();
    p.returns("maybe_decimals", (&a,), Some(7u32));
    let expected = TokenClient::new(p.env(), &a);
    assert_eq!(name, wire(&p, Some(expected.name())));
    assert_eq!(symbol, wire(&p, Some(expected.symbol())));
}

#[test]
fn a_fallible_asset_read_keeps_the_returned_metadata() {
    let (p, [a, ..]) = setup();
    let name = p.compare("asset_maybe_name", (&a,)).unwrap();
    let symbol = p.compare("asset_maybe_symbol", (&a,)).unwrap();
    p.returns("asset_maybe_decimals", (&a,), Some(7u32));
    let expected = TokenClient::new(p.env(), &a);
    assert_eq!(name, wire(&p, Some(expected.name())));
    assert_eq!(symbol, wire(&p, Some(expected.symbol())));
}

#[test]
fn an_unknown_asset_is_distinct_from_an_account_with_no_balance() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("maybe_balance", (&a, &v), Some(0i128));
    p.returns("maybe_balance", (&s, &u), None::<i128>);
    p.returns("asset_maybe_balance", (&s, &u), None::<i128>);
}

#[test]
fn a_negative_grant_returns_failure_without_replacing_the_old_allowance() {
    let (p, [a, _, u, _, s]) = setup();
    p.returns("maybe_approve", (&a, &u, &s, 49i128, 123u32), true);
    p.returns("maybe_approve", (&a, &u, &s, -1i128, 123u32), false);
    p.returns("maybe_allowance", (&a, &u, &s), Some(49i128));
}

#[test]
fn a_recoverable_delegated_token_call_spends_only_on_success() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("maybe_transfer_from", (&a, &s, &u, &v, 4i128), false);
    p.returns("maybe_approve", (&a, &u, &s, 9i128, 123u32), true);
    p.returns("maybe_transfer_from", (&a, &s, &u, &v, 4i128), true);
    p.returns("maybe_burn_from", (&a, &s, &u, 6i128), false);
    p.returns("maybe_burn_from", (&a, &s, &u, 5i128), true);
    p.returns("maybe_balance", (&a, &u), Some(491i128));
    p.returns("maybe_allowance", (&a, &u, &s), Some(0i128));
}

#[test]
fn recovering_from_a_failed_owner_burn_preserves_the_tokens() {
    let (p, [a, _, u, ..]) = setup();
    p.returns("maybe_burn", (&a, &u, 501i128), false);
    p.returns("maybe_burn", (&a, &u, 500i128), true);
    p.returns("maybe_balance", (&a, &u), Some(0i128));
}

#[test]
fn the_asset_client_can_retry_after_expired_approval() {
    let (p, [a, _, u, v, s]) = setup();
    p.returns("asset_maybe_approve", (&a, &u, &s, 20i128, 99u32), false);
    p.returns("asset_maybe_transfer_from", (&a, &s, &u, &v, 12i128), false);
    p.returns("asset_maybe_approve", (&a, &u, &s, 20i128, 100u32), true);
    p.returns("asset_maybe_transfer_from", (&a, &s, &u, &v, 12i128), true);
    p.returns("asset_maybe_burn_from", (&a, &s, &u, 9i128), false);
    p.returns("asset_maybe_burn_from", (&a, &s, &u, 7i128), true);
    p.returns("asset_maybe_allowance", (&a, &u, &s), Some(1i128));
    p.returns("asset_maybe_balance", (&a, &v), Some(12i128));
}

#[test]
fn the_asset_client_recovers_from_a_frozen_account() {
    let (p, [a, admin, u, v, _]) = setup();
    p.returns("asset_maybe_set_authorized", (&a, &admin, &u, false), true);
    p.returns("asset_maybe_authorized", (&a, &u), Some(false));
    p.returns("asset_maybe_transfer", (&a, &u, &v, 3i128), false);
    p.returns("asset_maybe_set_authorized", (&a, &admin, &u, true), true);
    p.returns("asset_maybe_transfer", (&a, &u, &v, 3i128), true);
    p.returns("asset_maybe_burn", (&a, &u, 1i128), true);
    p.returns("asset_maybe_balance", (&a, &u), Some(496i128));
}

#[test]
fn issuer_operations_recover_after_authority_changes() {
    let (p, [a, admin, u, v, _]) = setup();
    p.returns("asset_maybe_admin", (&a,), Some(&admin));
    p.returns("asset_maybe_set_admin", (&a, &admin, &v), true);
    p.returns("asset_maybe_admin", (&a,), Some(&v));
    p.returns("asset_maybe_mint", (&a, &admin, &u, 4i128), false);
    p.returns("asset_maybe_balance", (&a, &u), Some(500i128));
    p.returns("asset_maybe_mint", (&a, &v, &u, 4i128), true);
    p.returns("asset_maybe_clawback", (&a, &v, &u, 505i128), false);
    p.returns("asset_maybe_clawback", (&a, &v, &u, 6i128), true);
    p.returns("asset_maybe_balance", (&a, &u), Some(498i128));
}

#[test]
fn a_fallible_trust_request_is_idempotent_for_a_contract() {
    let (p, [a, _, _, v, _]) = setup();
    p.returns("asset_maybe_trust", (&a, &v), true);
    p.returns("asset_maybe_trust", (&a, &v), true);
    p.returns("asset_maybe_balance", (&a, &v), Some(0i128));
}
