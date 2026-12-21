use super::support::*;
use soroban_sdk::{
    contractclient,
    testutils::{Address as _, Ledger},
    Address, Env, String,
};

#[contractclient(name = "NftClient")]
pub trait Collection {
    fn mint(e: Env, to: Address) -> u32;
    fn mint_range(e: Env, to: Address, amount: u32) -> u32;
    fn name(e: Env) -> String;
    fn symbol(e: Env) -> String;
    fn token_uri(e: Env, token_id: u32) -> String;
    fn balance(e: Env, account: Address) -> u32;
    fn owner_of(e: Env, token_id: u32) -> Address;
    fn total_supply(e: Env) -> u32;
    fn get_token_id(e: Env, index: u32) -> u32;
    fn get_owner_token_id(e: Env, owner: Address, index: u32) -> u32;
    fn transfer(e: Env, from: Address, to: Address, token_id: u32);
    fn transfer_from(e: Env, spender: Address, from: Address, to: Address, token_id: u32);
    fn approve(e: Env, approver: Address, approved: Address, token_id: u32, live_until_ledger: u32);
    fn get_approved(e: Env, token_id: u32) -> Option<Address>;
    fn approve_for_all(e: Env, owner: Address, operator: Address, live_until_ledger: u32);
    fn is_approved_for_all(e: Env, owner: Address, operator: Address) -> bool;
    fn burn(e: Env, from: Address, token_id: u32);
    fn burn_from(e: Env, spender: Address, from: Address, token_id: u32);
    fn royalty_info(e: Env, token_id: u32, sale_price: i128) -> (Address, i128);
    fn mint_with_royalty(e: Env, to: Address, receiver: Address, basis_points: u32) -> u32;
    fn set_default_royalty(e: Env, receiver: Address, basis_points: u32, operator: Address);
    fn set_token_royalty(
        e: Env,
        token_id: u32,
        receiver: Address,
        basis_points: u32,
        operator: Address,
    );
    fn remove_token_royalty(e: Env, token_id: u32, operator: Address);
}

pub fn deploy(e: &Env, owner: &Address) -> Address {
    e.register(
        COLLECTIBLE.as_slice(),
        (
            String::from_str(e, "ipfs://gallery/"),
            String::from_str(e, "Gallery"),
            String::from_str(e, "ART"),
            owner,
        ),
    )
}

#[test]
fn the_maximum_range_issues_consecutive_ids_and_rejects_overflow_before_issuance() {
    let e = environment();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let buyer = Address::generate(&e);
    let addr = deploy(&e, &owner);
    let c = NftClient::new(&e, &addr);
    assert_eq!(c.name(), String::from_str(&e, "Gallery"));
    assert_eq!(c.symbol(), String::from_str(&e, "ART"));
    assert_eq!(c.mint_range(&buyer, &8), 0);
    assert_eq!(e.auths()[0].0, owner);
    assert_eq!(c.token_uri(&0), String::from_str(&e, "ipfs://gallery/0"));
    assert_eq!(c.get_owner_token_id(&buyer, &7), 7);
    assert!(c.try_mint_range(&buyer, &9).is_err());
    assert_eq!(c.total_supply(), 8);
    assert_eq!(c.mint_range(&buyer, &3), 8);
    assert_eq!(c.token_uri(&10), String::from_str(&e, "ipfs://gallery/10"));
    assert_eq!(c.balance(&buyer), 11);
}

#[test]
fn transferring_and_burning_patch_both_indexes_and_never_recycle_the_id() {
    let e = environment();
    e.mock_all_auths();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let addr = deploy(&e, &alice);
    let c = NftClient::new(&e, &addr);
    c.mint_range(&alice, &4);
    c.transfer(&alice, &bob, &1);
    assert_eq!(c.get_owner_token_id(&alice, &1), 3);
    assert_eq!(c.get_owner_token_id(&bob, &0), 1);
    c.burn(&bob, &1);
    assert_eq!(c.get_token_id(&1), 3);
    assert_eq!(c.total_supply(), 3);
    assert!(c.try_owner_of(&1).is_err());
    assert!(c.try_token_uri(&1).is_err());
    assert_eq!(c.mint(&bob), 4);
}

#[test]
fn single_id_approval_expires_or_clears_on_transfer() {
    let e = environment();
    e.mock_all_auths();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let broker = Address::generate(&e);
    let addr = deploy(&e, &alice);
    let c = NftClient::new(&e, &addr);
    let id = c.mint(&alice);
    assert!(c.try_transfer_from(&broker, &alice, &bob, &id).is_err());
    c.approve(&alice, &broker, &id, &101);
    assert_eq!(c.get_approved(&id), Some(broker.clone()));
    e.ledger().set_sequence_number(102);
    assert_eq!(c.get_approved(&id), None);
    assert!(c.try_transfer_from(&broker, &alice, &bob, &id).is_err());
    c.approve(&alice, &broker, &id, &120);
    c.transfer_from(&broker, &alice, &bob, &id);
    assert_eq!(c.owner_of(&id), bob);
    assert_eq!(c.get_approved(&id), None);
    assert!(c.try_burn_from(&broker, &bob, &id).is_err());
}

#[test]
fn revoking_an_operator_disables_delegated_burn() {
    let e = environment();
    e.mock_all_auths();
    let alice = Address::generate(&e);
    let broker = Address::generate(&e);
    let addr = deploy(&e, &alice);
    let c = NftClient::new(&e, &addr);
    c.mint_range(&alice, &2);
    c.approve_for_all(&alice, &broker, &105);
    assert!(c.is_approved_for_all(&alice, &broker));
    c.burn_from(&broker, &alice, &0);
    c.approve_for_all(&alice, &broker, &0);
    assert!(!c.is_approved_for_all(&alice, &broker));
    assert!(c.try_burn_from(&broker, &alice, &1).is_err());
    assert_eq!(c.total_supply(), 1);
}

#[test]
fn royalties_fall_back_to_the_issuer_setting_and_round_down() {
    let e = environment();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let artist = Address::generate(&e);
    let addr = deploy(&e, &owner);
    let c = NftClient::new(&e, &addr);
    c.set_default_royalty(&owner, &300, &owner);
    let id = c.mint_with_royalty(&owner, &artist, &500);
    assert_eq!(c.royalty_info(&id, &101), (artist.clone(), 5));
    assert!(c
        .try_set_token_royalty(&id, &owner, &10001, &owner)
        .is_err());
    assert!(c
        .try_set_token_royalty(&id, &artist, &777, &artist)
        .is_err());
    c.set_token_royalty(&id, &artist, &10000, &owner);
    assert_eq!(c.royalty_info(&id, &i128::MAX), (artist, i128::MAX));
    c.remove_token_royalty(&id, &owner);
    assert_eq!(c.royalty_info(&id, &399), (owner, 11));
}
