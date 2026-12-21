use super::support::*;
use soroban_sdk::{
    contractclient, contracttype,
    testutils::{Address as _, Events, Ledger},
    token, Address, Env,
};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Open = 0,
    Paid = 1,
    Cancelled = 2,
    Expired = 3,
}
#[contracttype]
#[derive(Clone)]
pub struct Invoice {
    pub payer: Address,
    pub amount: i128,
    pub expiry: u64,
    pub status: Status,
}

#[contractclient(name = "Payments")]
pub trait PaymentsApi {
    fn create(e: Env, id: u64, payer: Address, amount: i128, expiry: u64);
    fn get(e: Env, id: u64) -> Invoice;
    fn pay(e: Env, id: u64);
    fn cancel(e: Env, id: u64);
}

#[contractclient(name = "Members")]
pub trait Registry {
    fn grant(e: Env, member: Address, until: u32);
    fn revoke(e: Env, member: Address);
    fn active(e: Env, member: Address) -> bool;
}

#[test]
fn revocation_is_per_address_and_expiry_is_exclusive() {
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let id = membership(&e, &admin);
    let club = Members::new(&e, &id);
    club.grant(&alice, &105);
    club.grant(&bob, &110);
    club.grant(&bob, &115);
    assert_eq!(e.auths()[0].0, admin);
    club.revoke(&alice);
    assert!(!club.active(&alice));
    e.ledger().set_sequence_number(114);
    assert!(club.active(&bob));
    e.ledger().set_sequence_number(115);
    assert!(!club.active(&bob));
    assert!(club.try_grant(&bob, &115).is_err());
    assert!(club.try_revoke(&alice).is_err());
}

#[test]
fn change_without_the_admin_fails() {
    let e = environment();
    let id = membership(&e, &Address::generate(&e));
    let club = Members::new(&e, &id);
    let alice = Address::generate(&e);
    assert!(club.try_grant(&alice, &200).is_err());
    assert!(!club.active(&alice));
}

#[test]
fn the_payer_and_asset_are_bound_to_the_record_and_a_payment_cannot_replay() {
    let e = environment();
    e.mock_all_auths();
    let merchant = Address::generate(&e);
    let payer = Address::generate(&e);
    let token = asset(&e, &payer);
    let id = invoice(&e, &merchant, &token);
    let payments = Payments::new(&e, &id);
    payments.create(&42, &payer, &605, &1_800);
    assert_eq!(e.auths()[0].0, merchant);
    assert_eq!(payments.get(&42).amount, 605);
    payments.pay(&42);
    assert_eq!(e.auths()[0].0, payer);
    assert_eq!(e.auths()[0].1.sub_invocations.len(), 1);
    assert_eq!(e.events().all().filter_by_contract(&id).events().len(), 1);
    assert_eq!(
        e.events().all().filter_by_contract(&token).events().len(),
        1
    );
    let client = token::Client::new(&e, &token);
    assert_eq!(client.balance(&payer), 99_395);
    assert_eq!(client.balance(&merchant), 605);
    assert_eq!(payments.get(&42).status, Status::Paid);
    assert!(payments.try_pay(&42).is_err());
    assert!(payments.try_create(&42, &payer, &700, &2_000).is_err());
}

#[test]
fn an_expired_invoice_is_never_payable() {
    let e = environment();
    e.mock_all_auths();
    let merchant = Address::generate(&e);
    let payer = Address::generate(&e);
    let id = invoice(&e, &merchant, &asset(&e, &payer));
    let payments = Payments::new(&e, &id);
    payments.create(&1, &payer, &1, &1_040);
    e.ledger().set_timestamp(1_040);
    assert_eq!(payments.get(&1).status, Status::Expired);
    assert!(payments.try_pay(&1).is_err());
}

#[test]
fn cancelling_a_bill_prevents_reuse() {
    let e = environment();
    e.mock_all_auths();
    let merchant = Address::generate(&e);
    let payer = Address::generate(&e);
    let id = invoice(&e, &merchant, &asset(&e, &payer));
    let payments = Payments::new(&e, &id);
    payments.create(&1, &payer, &1, &1_040);
    payments.cancel(&1);
    assert_eq!(payments.get(&1).status, Status::Cancelled);
    assert!(payments.try_create(&1, &payer, &10, &1_100).is_err());
    assert!(payments.try_pay(&1).is_err());
}

#[test]
fn failed_payment_rolls_back_then_can_be_retried() {
    let e = environment();
    e.mock_all_auths();
    let merchant = Address::generate(&e);
    let payer = Address::generate(&e);
    let rich = Address::generate(&e);
    let token = asset(&e, &rich);
    let id = invoice(&e, &merchant, &token);
    let payments = Payments::new(&e, &id);
    payments.create(&1, &payer, &500, &1_800);
    assert!(payments.try_pay(&1).is_err());
    assert!(e.events().all().events().is_empty());
    assert_eq!(payments.get(&1).status, Status::Open);
    token::Client::new(&e, &token).transfer(&rich, &payer, &500);
    payments.pay(&1);
    assert_eq!(payments.get(&1).status, Status::Paid);
}
