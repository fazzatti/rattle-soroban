use super::support::*;
use soroban_sdk::{
    contractclient,
    testutils::{Address as _, IssuerFlags, Ledger},
    token, vec,
    xdr::ToXdr,
    Address, Bytes, BytesN, Env, IntoVal, Symbol, TryFromVal, Val, Vec,
};

#[contractclient(name = "AdminClient")]
pub trait Admin {
    fn set_policy(e: Env, account: Address, allow: bool, block: bool);
    fn pause(e: Env, stop: bool);
    fn mint(e: Env, to: Address, amount: i128);
    fn delegate(e: Env, account: Address, to: Address);
    fn units_at_checkpoint(e: Env, account: Address, at: u32) -> i128;
    fn clawback(e: Env, account: Address, amount: i128);
    fn migrate(e: Env, next: Address);
    fn info(e: Env, account: Address) -> (Address, bool);
    fn mandate(e: Env, holder: Address, amount: i128, until: u32) -> i128;
    fn burn_allowed(e: Env, holder: Address, amount: i128);
}

#[test]
fn a_sac_admin_enforces_policy_before_issuance_and_moves_voting_units() {
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let account = Address::generate(&e);
    let proxy = Address::generate(&e);
    let asset = e.register_stellar_asset_contract_v2(admin.clone());
    asset.issuer().set_flag(IssuerFlags::RevocableFlag);
    asset.issuer().set_flag(IssuerFlags::ClawbackEnabledFlag);
    let id = e.register(
        checked(include_str!("../../../fixtures/asset.rt")).as_slice(),
        (&admin, asset.address(), 100i128, true),
    );
    let sac = token::StellarAssetClient::new(&e, &asset.address());
    sac.set_admin(&id);
    let c = AdminClient::new(&e, &id);
    assert!(c.try_mint(&account, &10).is_err());
    c.set_policy(&account, &true, &false);
    c.mint(&account, &100);
    assert!(c.try_mint(&account, &1).is_err());
    e.ledger().set_sequence_number(110);
    c.delegate(&account, &proxy);
    assert_eq!(c.units_at_checkpoint(&account, &100), 100);
    assert!(c.try_units_at_checkpoint(&proxy, &110).is_err());
    e.ledger().set_sequence_number(120);
    assert_eq!(c.units_at_checkpoint(&proxy, &110), 100);
    c.clawback(&account, &25);
    e.ledger().set_sequence_number(130);
    assert_eq!(c.units_at_checkpoint(&proxy, &120), 75);
    assert_eq!(
        token::Client::new(&e, &asset.address()).balance(&account),
        75
    );
    c.set_policy(&account, &true, &true);
    assert!(!sac.authorized(&account));
    assert_eq!(c.info(&account), (id.clone(), false));
    c.migrate(&admin);
    assert_eq!(sac.admin(), admin);
}

#[contractclient(name = "GrantClient")]
pub trait Grant {
    fn vested(e: Env, at: u64) -> i128;
    fn release(e: Env) -> i128;
}

#[test]
fn stepped_vesting_pays_only_the_difference_from_the_previous_release() {
    let e = environment();
    e.mock_all_auths();
    let sponsor = Address::generate(&e);
    let recipient = Address::generate(&e);
    let asset = asset(&e, &sponsor);
    let id = e.register(
        checked(include_str!("../../../fixtures/vesting.rt")).as_slice(),
        (&asset, &recipient, 101i128, 1000u64, 100u64, 25u64),
    );
    let c = GrantClient::new(&e, &id);
    let token = token::Client::new(&e, &asset);
    token.transfer(&sponsor, &id, &101);
    assert_eq!(c.vested(&999), 0);
    assert_eq!(c.vested(&1024), 0);
    assert_eq!(c.vested(&1025), 25);
    assert_eq!(c.vested(&1099), 75);
    e.ledger().set_timestamp(1079);
    assert_eq!(c.release(), 75);
    assert!(c.try_release().is_err());
    e.ledger().set_timestamp(1100);
    assert_eq!(c.release(), 26);
    assert_eq!(token.balance(&recipient), 101);
}

#[test]
fn linear_vesting_rounds_a_fraction_down_until_the_last_second() {
    let e = environment();
    let holder = Address::generate(&e);
    let id = e.register(
        checked(include_str!("../../../fixtures/vesting.rt")).as_slice(),
        (Address::generate(&e), &holder, 11i128, 1000u64, 10u64, 1u64),
    );
    let c = GrantClient::new(&e, &id);
    assert_eq!(c.vested(&1003), 3);
    assert_eq!(c.vested(&1009), 9);
    assert_eq!(c.vested(&1010), 11);
}

#[contractclient(name = "RelayClient")]
pub trait Relay {
    fn approve(e: Env, target: Address, enabled: bool);
    fn forward(
        e: Env,
        payer: Address,
        target: Address,
        method: Symbol,
        args: Vec<Val>,
        fee: i128,
        nonce: BytesN<32>,
    ) -> Val;
}

#[test]
fn a_failed_forwarded_call_reverts_the_fee_and_nonce_together() {
    let e = environment();
    e.mock_all_auths();
    let relayer = Address::generate(&e);
    let payer = Address::generate(&e);
    let asset = asset(&e, &payer);
    let id = e.register(
        checked(include_str!("../../../fixtures/forwarder.rt")).as_slice(),
        (&relayer, &asset, true),
    );
    let c = RelayClient::new(&e, &id);
    let token = token::Client::new(&e, &asset);
    let nonce = BytesN::from_array(&e, &[99; 32]);
    let method = Symbol::new(&e, "balance");
    let args = vec![&e, payer.into_val(&e)];
    assert!(c
        .try_forward(&payer, &asset, &method, &args, &7, &nonce)
        .is_err());
    c.approve(&asset, &true);
    assert!(c
        .try_forward(&payer, &asset, &Symbol::new(&e, "bad"), &args, &7, &nonce)
        .is_err());
    assert_eq!(token.balance(&relayer), 0);
    let reply = c.forward(&payer, &asset, &method, &args, &7, &nonce);
    assert_eq!(i128::try_from_val(&e, &reply).unwrap(), 99_993);
    assert_eq!(token.balance(&relayer), 7);
    assert!(c
        .try_forward(&payer, &asset, &method, &args, &7, &nonce)
        .is_err());
    assert_eq!(token.balance(&relayer), 7);
}

#[contractclient(name = "DistributionClient")]
pub trait Airdrop {
    fn claim(e: Env, index: u32, who: Address, amount: i128, proof: Vec<BytesN<32>>);
    fn vote(e: Env, index: u32, who: Address, weight: i128, proof: Vec<BytesN<32>>, choice: Symbol);
}

#[test]
fn an_ordered_merkle_branch_binds_amount_recipient_and_position() {
    let e = environment();
    e.mock_all_auths();
    let sponsor = Address::generate(&e);
    let first = Address::generate(&e);
    let second = Address::generate(&e);
    let asset = asset(&e, &sponsor);
    let mut left = Bytes::from_array(&e, &[0]);
    left.append(&(0u32, first.clone(), 40i128).to_xdr(&e));
    let mut right = Bytes::from_array(&e, &[0]);
    right.append(&(1u32, second.clone(), 60i128).to_xdr(&e));
    let a = e.crypto().sha256(&left).to_bytes();
    let b = e.crypto().sha256(&right).to_bytes();
    let mut node = Bytes::from_array(&e, &[1]);
    node.append(&a.to_bytes());
    node.append(&b.to_bytes());
    let root = e.crypto().sha256(&node).to_bytes();
    let id = e.register(
        checked(include_str!("../../../fixtures/distribution.rt")).as_slice(),
        (&asset, &root),
    );
    let c = DistributionClient::new(&e, &id);
    let token = token::Client::new(&e, &asset);
    token.transfer(&sponsor, &id, &100);
    let proof = vec![&e, a];
    assert!(c.try_claim(&1, &second, &61, &proof).is_err());
    assert!(c.try_claim(&1, &first, &60, &proof).is_err());
    assert!(c.try_claim(&0, &second, &60, &proof).is_err());
    c.claim(&1, &second, &60, &proof);
    assert!(c.try_claim(&1, &second, &60, &proof).is_err());
    c.claim(&0, &first, &40, &vec![&e, b]);
    assert_eq!(token.balance(&first), 40);
    assert_eq!(token.balance(&second), 60);
    let yes = Symbol::new(&e, "yes");
    c.vote(&1, &second, &60, &proof, &yes);
    assert!(c.try_vote(&1, &second, &60, &proof, &yes).is_err());
}

#[test]
fn an_allowance_limits_burns_and_a_rejected_burn_preserves_voting_units() {
    let e = environment();
    e.mock_all_auths();
    let manager = Address::generate(&e);
    let holder = Address::generate(&e);
    let asset = e
        .register_stellar_asset_contract_v2(manager.clone())
        .address();
    let id = e.register(
        checked(include_str!("../../../fixtures/asset.rt")).as_slice(),
        (&manager, &asset, 100i128, false),
    );
    let sac = token::StellarAssetClient::new(&e, &asset);
    sac.set_admin(&id);
    let c = AdminClient::new(&e, &id);
    c.mint(&holder, &100);
    assert_eq!(c.info(&holder), (id.clone(), true));
    assert_eq!(c.mandate(&holder, &35, &150), 35);
    c.burn_allowed(&holder, &15);
    assert!(c.try_burn_allowed(&holder, &21).is_err());
    assert_eq!(sac.balance(&holder), 85);
    assert_eq!(sac.allowance(&holder, &id), 20);
    e.ledger().set_sequence_number(110);
    assert_eq!(c.units_at_checkpoint(&holder, &100), 85);
}
