use super::support::*;
use soroban_sdk::{
    contractclient,
    testutils::{Address as _, Events, Ledger},
    token, Address, Env, String,
};

#[contractclient(name = "VaultClient")]
pub trait Vault {
    fn name(e: Env) -> String;
    fn symbol(e: Env) -> String;
    fn decimals(e: Env) -> u32;
    fn query_asset(e: Env) -> Address;
    fn total_assets(e: Env) -> i128;
    fn total_supply(e: Env) -> i128;
    fn balance(e: Env, id: Address) -> i128;
    fn convert_to_shares(e: Env, assets: i128) -> i128;
    fn convert_to_assets(e: Env, shares: i128) -> i128;
    fn preview_mint(e: Env, shares: i128) -> i128;
    fn preview_deposit(e: Env, assets: i128) -> i128;
    fn preview_redeem(e: Env, shares: i128) -> i128;
    fn preview_withdraw(e: Env, assets: i128) -> i128;
    fn max_deposit(e: Env, receiver: Address) -> i128;
    fn max_mint(e: Env, receiver: Address) -> i128;
    fn max_redeem(e: Env, owner: Address) -> i128;
    fn max_withdraw(e: Env, owner: Address) -> i128;
    fn mint(e: Env, shares: i128, receiver: Address, from: Address, operator: Address) -> i128;
    fn deposit(e: Env, assets: i128, receiver: Address, from: Address, operator: Address) -> i128;
    fn withdraw(e: Env, assets: i128, receiver: Address, owner: Address, operator: Address)
        -> i128;
    fn redeem(e: Env, shares: i128, receiver: Address, owner: Address, operator: Address) -> i128;
    fn transfer(e: Env, from: Address, to: Address, amount: i128);
    fn transfer_from(e: Env, spender: Address, from: Address, to: Address, amount: i128);
    fn approve(e: Env, owner: Address, spender: Address, amount: i128, expiration_ledger: u32);
    fn allowance(e: Env, owner: Address, spender: Address) -> i128;
}

struct Pool {
    e: Env,
    id: Address,
    asset: Address,
    user: Address,
}

fn pool() -> Pool {
    let e = environment();
    e.mock_all_auths();
    let user = Address::generate(&e);
    let asset = asset(&e, &user);
    let id = vault(&e, &asset);
    Pool { e, id, asset, user }
}

#[test]
fn deposit_mints_shares_against_the_real_asset_balance() {
    let Pool { e, id, asset, user } = pool();
    let v = VaultClient::new(&e, &id);
    assert_eq!(v.query_asset(), asset);
    assert_eq!(v.name(), String::from_str(&e, "Testnet Vault Share"));
    assert_eq!(v.symbol(), String::from_str(&e, "TVS"));
    assert_eq!(v.decimals(), 7);
    assert_eq!(v.preview_deposit(&5_000), 5_000);
    assert_eq!(v.deposit(&5_000, &user, &user, &user), 5_000);
    assert_eq!(e.auths()[0].0, user);
    assert_eq!(e.auths()[0].1.sub_invocations.len(), 1);
    let events = e.events().all();
    assert_eq!(events.filter_by_contract(&asset).events().len(), 1);
    assert_eq!(events.filter_by_contract(&id).events().len(), 1);
    assert_eq!(v.total_assets(), 5_000);
    assert_eq!(v.total_supply(), 5_000);
    assert_eq!(v.balance(&user), 5_000);
    assert_eq!(token::Client::new(&e, &asset).balance(&user), 95_000);
}

#[test]
fn donation_changes_the_exchange_rate_and_rounds_in_favor_of_the_pool() {
    let Pool { e, id, asset, user } = pool();
    let v = VaultClient::new(&e, &id);
    v.deposit(&99, &user, &user, &user);
    token::Client::new(&e, &asset).transfer(&user, &id, &50);
    assert_eq!(v.convert_to_shares(&2), 1);
    assert_eq!(v.convert_to_assets(&1), 1);
    assert_eq!(v.preview_deposit(&2), 1);
    assert_eq!(v.preview_mint(&1), 2);
    assert_eq!(v.preview_withdraw(&2), 2);
    assert_eq!(v.preview_redeem(&1), 1);
    assert_eq!(v.mint(&1, &user, &user, &user), 2);
    assert_eq!(v.total_supply(), 100);
    assert_eq!(v.total_assets(), 151);
}

#[test]
fn withdraw_and_redeem_return_assets_and_retire_shares() {
    let Pool { e, id, asset, user } = pool();
    let v = VaultClient::new(&e, &id);
    assert_eq!(v.max_mint(&user), i128::MAX - 1);
    assert_eq!(v.max_deposit(&user), i128::MAX - 1);
    v.deposit(&1_000, &user, &user, &user);
    assert_eq!(v.max_redeem(&user), 1_000);
    assert_eq!(v.max_withdraw(&user), 1_000);
    assert_eq!(v.withdraw(&400, &user, &user, &user), 400);
    assert_eq!(v.redeem(&600, &user, &user, &user), 600);
    assert_eq!(v.balance(&user), 0);
    assert_eq!(v.total_assets(), 0);
    assert_eq!(v.total_supply(), 0);
    assert_eq!(token::Client::new(&e, &asset).balance(&user), 100_000);
}

#[test]
fn insufficient_assets_revert_without_minting_shares() {
    let Pool { e, id, user, .. } = pool();
    let v = VaultClient::new(&e, &id);
    assert!(v.try_deposit(&100_001, &user, &user, &user).is_err());
    assert_eq!(v.total_supply(), 0);
    assert_eq!(v.total_assets(), 0);
    assert!(v.try_deposit(&1_000, &user, &id, &user).is_err());
}

#[test]
fn an_unauthorized_operator_cannot_withdraw_someone_elses_shares() {
    let Pool { e, id, user, .. } = pool();
    let v = VaultClient::new(&e, &id);
    v.deposit(&100, &user, &user, &user);
    let stranger = Address::generate(&e);
    assert!(v.try_withdraw(&1, &stranger, &user, &stranger).is_err());
    assert_eq!(v.balance(&user), 100);
}

#[test]
fn shared_allowance_limits_delegated_redemption_and_transfers() {
    let Pool { e, id, user, .. } = pool();
    let v = VaultClient::new(&e, &id);
    v.deposit(&100, &user, &user, &user);
    let bob = Address::generate(&e);
    v.approve(&user, &bob, &50, &110);
    assert_eq!(v.redeem(&20, &bob, &user, &bob), 20);
    v.transfer_from(&bob, &user, &bob, &25);
    assert_eq!(v.allowance(&user, &bob), 5);
    assert_eq!(v.balance(&user), 55);
    v.transfer(&bob, &user, &10);
    assert_eq!(v.balance(&bob), 15);
    e.ledger().set_sequence_number(111);
    assert!(v.try_redeem(&1, &bob, &user, &bob).is_err());
    assert_eq!(v.total_supply(), 80);
}

#[test]
fn real_auth_enforcement_rejects_unsigned_deposits() {
    let Pool { e, id, user, .. } = pool();
    let v = VaultClient::new(&e, &id);
    e.set_auths(&[]);
    assert!(v.try_deposit(&50, &user, &user, &user).is_err());
    assert_eq!(v.balance(&user), 0);
}

#[test]
fn zero_share_deposit_is_rejected_after_a_donation() {
    let Pool { e, id, user, asset } = pool();
    let v = VaultClient::new(&e, &id);
    token::Client::new(&e, &asset).transfer(&user, &id, &10_000);
    assert!(v.try_deposit(&1, &user, &user, &user).is_err());
    assert_eq!(v.total_assets(), 10_000);
    assert_eq!(v.total_supply(), 0);
}

#[test]
fn delegated_deposit_consumes_the_underlying_asset_allowance() {
    let Pool { e, id, asset, user } = pool();
    let v = VaultClient::new(&e, &id);
    let operator = Address::generate(&e);
    let payment = token::Client::new(&e, &asset);
    payment.approve(&user, &operator, &880, &120);
    assert_eq!(v.deposit(&750, &user, &user, &operator), 750);
    assert_eq!(e.auths()[0].0, operator);
    assert_eq!(payment.allowance(&user, &operator), 130);
    assert_eq!(payment.balance(&id), 750);
    assert_eq!(v.balance(&user), 750);
}

#[test]
fn operator_cannot_mint_from_an_unconsenting_payer() {
    let Pool { e, id, asset, user } = pool();
    let v = VaultClient::new(&e, &id);
    let operator = Address::generate(&e);
    assert!(v.try_mint(&10, &operator, &user, &operator).is_err());
    assert_eq!(token::Client::new(&e, &asset).balance(&id), 0);
    assert_eq!(v.total_supply(), 0);
}

#[test]
fn incoming_capacity_is_receiver_independent_and_respects_the_supply_limit() {
    let Pool { e, id, user, .. } = pool();
    let v = VaultClient::new(&e, &id);
    assert_eq!(v.max_deposit(&id), i128::MAX - 1);
    assert_eq!(v.max_mint(&id), i128::MAX - 1);
    assert_eq!(v.max_deposit(&user), i128::MAX - 1);
    v.deposit(&123, &user, &user, &user);
    assert_eq!(v.max_deposit(&user), i128::MAX - 124);
    assert_eq!(v.max_mint(&user), i128::MAX - 124);
    assert_eq!(v.max_redeem(&user), 123);
    assert_eq!(v.max_withdraw(&user), 123);
}

#[test]
fn a_vault_event_separates_indexed_addresses_from_named_amounts() {
    use soroban_sdk::xdr::{ContractEventBody, ScVal};
    let Pool { e, id, user, .. } = pool();
    let v = VaultClient::new(&e, &id);
    v.deposit(&123, &user, &user, &user);
    let events = e.events().all().filter_by_contract(&id);
    let ContractEventBody::V0(event) = &events.events()[0].body;
    assert_eq!(event.topics.len(), 4);
    assert_eq!(
        event.topics[0],
        ScVal::Symbol("deposit".try_into().unwrap())
    );
    let ScVal::Map(Some(data)) = &event.data else {
        panic!("expected a map payload")
    };
    assert_eq!(data[0].key, ScVal::Symbol("assets".try_into().unwrap()));
    assert_eq!(data[1].key, ScVal::Symbol("shares".try_into().unwrap()));
}

#[test]
fn the_highest_supported_decimal_offset_preserves_a_round_trip() {
    let e = environment();
    e.mock_all_auths();
    let user = Address::generate(&e);
    let asset = asset(&e, &user);
    let id = scaled_vault(&e, &asset, 10);
    let v = VaultClient::new(&e, &id);
    assert_eq!(v.decimals(), 17);
    assert_eq!(v.preview_deposit(&20), 200_000_000_000);
    assert_eq!(v.deposit(&20, &user, &user, &user), 200_000_000_000);
    assert_eq!(v.redeem(&200_000_000_000, &user, &user, &user), 20);
    assert_eq!(v.total_supply(), 0);
    assert_eq!(v.total_assets(), 0);
}

#[test]
fn nonzero_offsets_use_virtual_shares_for_both_rounding_directions() {
    let e = environment();
    e.mock_all_auths();
    let user = Address::generate(&e);
    let asset = asset(&e, &user);
    let id = scaled_vault(&e, &asset, 2);
    let v = VaultClient::new(&e, &id);
    assert_eq!(v.max_mint(&user), i128::MAX - 100);
    assert_eq!(v.max_deposit(&user), (i128::MAX - 100) / 100);
    v.deposit(&99, &user, &user, &user);
    token::Client::new(&e, &asset).transfer(&user, &id, &9);
    assert_eq!(v.preview_deposit(&1), 91);
    assert_eq!(v.preview_withdraw(&1), 92);
    assert_eq!(v.preview_mint(&92), 2);
    assert_eq!(v.preview_redeem(&92), 1);
    assert_eq!(v.max_redeem(&user), 9_900);
    assert_eq!(v.max_withdraw(&user), 107);
}
