//! These contracts come from the pinned Stellar examples. Each pair uses
//! one untouched Rust source and its mechanical port. The runner checks
//! identical Wasm for every port with a required verified build.
use super::{artifacts, metrics, Guest, Pair};
use soroban_sdk::{testutils::Address as _, token, Address, Env};
use std::{fs, path::PathBuf};

mod account;
mod assets;
mod basics;
mod ethereum;
mod lifecycle;
mod ttl;
mod types;
mod verifier;

fn record_auth(p: &Pair) {
    p.env().mock_all_auths();
    p.rattle.env.mock_all_auths();
}

fn asset(e: &Env, owner: &Address, amount: i128) -> Address {
    let id = e
        .register_stellar_asset_contract_v2(Address::generate(e))
        .address();
    token::StellarAssetClient::new(e, &id).mint(owner, &amount);
    id
}

fn deploy<T: std::fmt::Debug + PartialEq>(
    name: &'static str,
    init: impl Fn(&mut Guest, &[u8]) -> T,
) -> (Pair, T) {
    let sdk = fs::read(artifacts().join(format!("rust/reference_{name}.wasm"))).unwrap();
    let rt = fs::read(artifacts().join(format!("rattle/{name}.wasm"))).unwrap();
    Pair::compare_interfaces(name, &sdk, &rt);
    let mut rust = Guest::empty();
    let mut rattle = Guest::empty();
    let accounts = init(&mut rust, &sdk);
    assert_eq!(accounts, init(&mut rattle, &rt));
    (Pair::registered(name, &sdk, rust, rattle), accounts)
}

#[test]
fn every_export_matches() {
    let root = artifacts();
    let contracts = fs::read_to_string(root.join("contracts")).unwrap();
    assert_eq!(contracts.lines().count(), 40, "review the pinned suite");
    let mut inventory = metrics::Inventory::default();
    for project in contracts.lines() {
        inventory.reference(&project.replace('-', "_"));
    }
    let dir =
        PathBuf::from(std::env::var_os("RATTLE_PARITY_REPORT").expect("run make test-stellar"));
    inventory.report(&dir);
    metrics::report(&dir);
}
