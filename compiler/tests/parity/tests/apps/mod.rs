//! Independent Rust and Rattle examples. Compare deployment, external calls
//! and the complete resulting state, including companion contracts.
use super::{artifacts, Guest, Pair};
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    token, Address, Env, String,
};
use std::fs;

mod assets;
#[path = "../../../host/tests/support/creation.rs"]
mod creation;
mod credits;
mod pickup;
mod rwa;
mod shipping;
mod vault;

fn bytes(name: &str) -> [std::vec::Vec<u8>; 2] {
    let path = artifacts();
    let rust = fs::read(path.join(format!("rust/example_{name}.wasm"))).unwrap();
    let rattle = fs::read(path.join(format!("rattle/example_{name}.wasm"))).unwrap();
    Pair::compare_interfaces(name, &rust, &rattle);
    [rust, rattle]
}

fn example<const N: usize>(
    name: &'static str,
    setup: impl Fn(&mut Guest, &[u8], usize) -> [Address; N],
) -> (Pair, [Address; N]) {
    let [reference, candidate] = bytes(name);
    let mut rust = Guest::empty();
    let mut rattle = Guest::empty();
    let accounts = setup(&mut rust, &reference, 0);
    assert_eq!(accounts, setup(&mut rattle, &candidate, 1));
    let p = Pair::registered(name, &reference, rust, rattle);
    record_auth(&p);
    (p, accounts)
}

fn record_auth(p: &Pair) {
    p.env().mock_all_auths();
    p.rattle.env.mock_all_auths();
}

fn unsigned(p: &Pair) {
    p.env().set_auths(&[]);
    p.rattle.env.set_auths(&[]);
}

fn advance(p: &Pair, ledger: u32, time: u64) {
    for env in [p.env(), &p.rattle.env] {
        env.ledger().set_sequence_number(ledger);
        env.ledger().set_timestamp(time);
    }
}

fn funded(env: &Env, user: &Address) -> Address {
    let admin = Address::generate(env);
    let asset = env.register_stellar_asset_contract_v2(admin).address();
    env.mock_all_auths();
    token::StellarAssetClient::new(env, &asset).mint(user, &100_000);
    asset
}

#[test]
fn a_greeting_matches_the_rust_string_and_empty_state() {
    let (p, []) = example("hello", |guest, wasm, _| {
        guest.register(&guest.address.clone(), wasm, ());
        []
    });
    p.returns("hello", (), String::from_str(p.env(), "Hello, World!"));
}

#[test]
fn two_counter_keys_remain_independent_on_auth_failure_and_retry() {
    let (p, [owner]) = example("counter", |g, wasm, _| {
        let owner = Address::generate(&g.env);
        g.register(&g.address.clone(), wasm, (&owner,));
        [owner]
    });
    p.returns("get", (), 0u32);
    p.returns("increment", (), 1u32);
    unsigned(&p);
    p.rejects("restricted_increment", ());
    p.returns("restricted_get", (), 0u32);
    record_auth(&p);
    p.returns("restricted_increment", (), 1u32);
    assert_eq!(p.env().auths()[0].0, owner);
    p.returns("restricted_increment", (), 2u32);
    p.returns("get", (), 1u32);
    p.returns("restricted_get", (), 2u32);
}

#[test]
fn membership_expires_at_the_exact_ledger_and_can_be_revoked() {
    let (p, [member]) = example("membership", |g, wasm, _| {
        let admin = Address::generate(&g.env);
        let member = Address::generate(&g.env);
        g.register(&g.address.clone(), wasm, (&admin,));
        [member]
    });
    p.rejects("grant", (&member, 100u32));
    p.returns("grant", (&member, 102u32), ());
    advance(&p, 101, 1_005);
    p.returns("active", (&member,), true);
    advance(&p, 102, 1_010);
    p.returns("active", (&member,), false);
    p.returns("grant", (&member, 120u32), ());
    p.returns("revoke", (&member,), ());
    p.rejects("revoke", (&member,));
    p.returns("active", (&member,), false);
}

fn local(g: &Guest, account: &Address) -> Address {
    use soroban_sdk::{xdr::ScAddress, TryFromVal};
    Address::try_from_val(&g.env, &ScAddress::from(account)).unwrap()
}

pub(super) fn check_exports(inventory: &mut super::metrics::Inventory) {
    let mut guests = 0;
    for entry in fs::read_dir("guest").unwrap() {
        let path = entry.unwrap().path();
        if !path.join("Cargo.toml").is_file() {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        let [sdk, rt] = bytes(name);
        inventory.include(name, &sdk, &rt);
        guests += 1;
    }
    assert_eq!(guests, 11, "review the public examples");
}
