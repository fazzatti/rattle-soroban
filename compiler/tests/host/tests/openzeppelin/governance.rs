use super::{
    asset, reference,
    surface::{setup, Proxy},
    HELLO,
};
use soroban_sdk::{
    contracttype, testutils::Address as _, token, vec, Address, BytesN, String, Symbol, Val, Vec,
};

#[test]
fn a_votes_token_moves_the_weight_of_a_delegated_balance() {
    let e = setup();
    let owner = Address::generate(&e);
    let voter = Address::generate(&e);
    let p = Proxy::new(&e, "fungible_votes_example", (&owner,));
    p.invoke::<()>("mint", (&owner, 60i128));
    p.invoke::<()>("delegate", (&owner, &voter));
    assert_eq!(p.invoke::<u128>("get_votes", (&voter,)), 60);
}

#[test]
fn a_governor_uses_the_voting_token_and_the_configured_ledger_period() {
    let e = setup();
    let owner = Address::generate(&e);
    let votes = Proxy::new(&e, "fungible_governor_token", (&owner,));
    votes.invoke::<()>("mint", (&owner, 100i128));
    assert_eq!(votes.invoke::<u128>("get_total_supply", ()), 100);
    let governor = Proxy::new(
        &e,
        "fungible_governor_contract",
        (&votes.target, 12u32, 60u32, 1u128, 5u128),
    );
    assert_eq!(
        governor.invoke::<Address>("get_token_contract", ()),
        votes.target
    );
    assert_eq!(governor.invoke::<u32>("voting_period", ()), 60);
    assert_eq!(governor.invoke::<u32>("voting_delay", ()), 12);
}

#[test]
fn a_governor_with_a_timelock_retains_its_separate_execution_delay() {
    let e = setup();
    let owner = Address::generate(&e);
    let votes = Proxy::new(&e, "governor_timelock_token", (&owner,));
    assert_eq!(
        votes.invoke::<Option<Address>>("get_owner", ()),
        Some(owner.clone())
    );
    let callers = vec![&e, owner.clone()];
    let timer = Proxy::new(
        &e,
        "timelock_controller_example",
        (20u32, &callers, &callers, Some(owner)),
    );
    assert_eq!(timer.invoke::<u32>("get_min_delay", ()), 20);
    let governor = Proxy::new(
        &e,
        "governor_timelock_contract",
        (&votes.target, &timer.target, 5u32, 40u32, 1u128, 5u128),
    );
    assert_eq!(governor.invoke::<Address>("timelock", ()), timer.target);
    assert_eq!(governor.invoke::<u32>("voting_delay", ()), 5);
}

#[test]
fn a_new_merkle_ballot_has_no_votes_on_either_side() {
    let e = setup();
    let p = Proxy::new(
        &e,
        "merkle_voting_example",
        (BytesN::from_array(&e, &[42; 32]),),
    );
    assert_eq!(p.invoke::<(i128, i128)>("get_vote_results", ()), (0, 0));
}

#[test]
fn a_permissionless_relayer_receives_the_fee_and_returns_the_unspent_maximum() {
    let e = setup();
    let user = Address::generate(&e);
    let relayer = Address::generate(&e);
    let id = asset(&e, &user);
    let target = e.register(HELLO.as_slice(), ());
    let p = Proxy::new(&e, "fee_forwarder_permissionless_example", ());
    let greeting = p.invoke::<String>(
        "forward",
        (
            &id,
            12i128,
            20i128,
            150u32,
            &target,
            Symbol::new(&e, "hello"),
            Vec::<Val>::new(&e),
            &user,
            &relayer,
        ),
    );
    assert_eq!(greeting, String::from_str(&e, "Hello, World!"));
    let c = token::Client::new(&e, &id);
    assert_eq!(c.balance(&relayer), 12);
    assert_eq!(c.balance(&user), 99_988);
    assert_eq!(c.allowance(&user, &p.target), 0);
}

#[test]
fn a_permissioned_forwarder_retains_the_fee_and_only_the_unused_allowance() {
    let e = setup();
    let user = Address::generate(&e);
    let relayer = Address::generate(&e);
    let id = asset(&e, &user);
    let target = e.register(HELLO.as_slice(), ());
    let p = Proxy::new(
        &e,
        "fee_forwarder_permissioned_example",
        (
            Address::generate(&e),
            Address::generate(&e),
            vec![&e, relayer.clone()],
        ),
    );
    let greeting = p.invoke::<String>(
        "forward",
        (
            &id,
            12i128,
            20i128,
            150u32,
            &target,
            Symbol::new(&e, "hello"),
            Vec::<Val>::new(&e),
            &user,
            &relayer,
        ),
    );
    assert_eq!(greeting, String::from_str(&e, "Hello, World!"));
    let c = token::Client::new(&e, &id);
    assert_eq!(c.balance(&p.target), 12);
    assert_eq!(c.allowance(&user, &p.target), 8);
}

#[contracttype]
#[derive(Clone, PartialEq, Debug)]
struct Score {
    points: u32,
    level: u32,
}

#[test]
fn an_existing_score_is_migrated_on_the_first_read_after_an_upgrade() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let player = Address::generate(&e);
    let before = Proxy::new(&e, "upgradeable_lazy_v1_example", (&admin,));
    before.invoke::<()>("grant_role", (&manager, Symbol::new(&e, "manager"), &admin));
    before.invoke::<()>("set_score", (&player, 55u32));
    assert_eq!(before.invoke::<u32>("get_score", (&player,)), 55);
    let code = e
        .deployer()
        .upload_contract_wasm(reference("upgradeable_lazy_v2_example").as_slice());
    before.invoke::<()>("upgrade", (code, &manager));
    let after = Proxy::for_target(&e, "upgradeable_lazy_v2_example", &before.target);
    assert_eq!(
        after.invoke::<Score>("get_score", (&player,)),
        Score {
            points: 55,
            level: 0
        }
    );
    after.invoke::<()>("set_score", (&player, 60u32, 2u32));
    assert_eq!(
        after.invoke::<Score>("get_score", (&player,)),
        Score {
            points: 60,
            level: 2
        }
    );
}

#[test]
fn the_upgrader_can_migrate_an_existing_token_without_losing_balances() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let old = Proxy::new(&e, "upgradeable_v1_example", (&admin, 300i128));
    old.invoke::<()>("grant_role", (&manager, Symbol::new(&e, "manager"), &admin));
    old.invoke::<()>(
        "grant_role",
        (&manager, Symbol::new(&e, "migrator"), &admin),
    );
    assert_eq!(old.invoke::<i128>("balance", (&admin,)), 300);
    let code = e
        .deployer()
        .upload_contract_wasm(reference("upgradeable_v2_example").as_slice());
    let upgrader = Proxy::new(&e, "upgrader_example", (&admin,));
    upgrader.invoke::<()>("upgrade", (&old.target, &manager, code));
    let new = Proxy::for_target(&e, "upgradeable_v2_example", &old.target);
    new.invoke::<()>("migrate", (&manager,));
    assert_eq!(new.invoke::<i128>("balance", (&admin,)), 300);
    assert_eq!(new.invoke::<i128>("total_supply", ()), 300);
}
