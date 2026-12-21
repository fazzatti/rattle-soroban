//! Start with the frozen beta examples or a supplied release. The network
//! is never used and no constructor runs a second time during an upgrade.
use super::{
    collectible::NftClient,
    rwa::{AssetClient, PolicyClient},
    support::*,
    vault::VaultClient,
};
use soroban_sdk::{testutils::Address as _, Address, ContractExecutable, Env, String, Symbol};

fn previous(name: &str, new: &[u8]) -> Vec<u8> {
    let root = std::env::var_os("RATTLE_PREVIOUS_WASM")
        .expect("use make test-host or point RATTLE_PREVIOUS_WASM at the earlier Wasm");
    let path = std::path::PathBuf::from(root).join(format!("example_{name}.wasm"));
    let bytes = std::fs::read(path).unwrap();
    assert!(
        bytes != new,
        "the {name} upgrade needs two distinct binaries"
    );
    bytes
}

fn upgrade(e: &Env, id: &Address, wasm: &[u8]) {
    let hash = e.deployer().upload_contract_wasm(wasm);
    e.as_contract(id, || {
        e.deployer()
            .update_current_contract(ContractExecutable::Wasm(hash));
    });
}

#[test]
fn issuance_holds_approvals_and_a_pending_administrator_survive_replacement() {
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let holder = Address::generate(&e);
    let next = Address::generate(&e);
    let policy = policy(&e, &admin, &manager);
    let id = e.register(
        previous("rwa", &RWA).as_slice(),
        (
            String::from_str(&e, "Bond"),
            String::from_str(&e, "BND"),
            &admin,
            &manager,
            &policy,
            &policy,
        ),
    );
    let p = PolicyClient::new(&e, &policy);
    p.bind_token(&id, &admin);
    p.set_eligibility(&holder, &1, &2_000);
    p.set_eligibility(&next, &1, &2_000);
    let c = AssetClient::new(&e, &id);
    c.mint(&holder, &1000, &manager);
    c.approve(&holder, &manager, &80, &180);
    c.freeze_partial_tokens(&holder, &100, &manager);
    c.transfer_admin_role(&next, &150);
    let issuer = c.try_onchain_id();
    let version = c.try_version();
    upgrade(&e, &id, &RWA);
    assert_eq!(c.try_onchain_id(), issuer);
    assert_eq!(c.try_version(), version);
    assert_eq!(c.name(), String::from_str(&e, "Bond"));
    assert_eq!(c.symbol(), String::from_str(&e, "BND"));
    assert_eq!(c.get_admin(), Some(admin));
    assert_eq!(c.has_role(&manager, &Symbol::new(&e, "manager")), Some(0));
    assert_eq!(c.identity_verifier(), policy);
    assert_eq!(c.compliance(), policy);
    assert_eq!(c.total_supply(), 1000);
    assert_eq!(c.balance(&holder), 1000);
    assert_eq!(c.get_frozen_tokens(&holder), 100);
    assert_eq!(c.allowance(&holder, &manager), 80);
    c.accept_admin_transfer();
    assert_eq!(c.get_admin(), Some(next.clone()));
    c.transfer_from(&manager, &holder, &next, &40);
    assert_eq!(c.balance(&next), 40);
    assert_eq!(c.allowance(&holder, &manager), 40);
}

#[test]
fn the_same_shares_still_redeem_against_the_underlying_asset() {
    let e = environment();
    e.mock_all_auths();
    let holder = Address::generate(&e);
    let spender = Address::generate(&e);
    let underlying = asset(&e, &holder);
    let id = e.register(
        previous("vault", &VAULT).as_slice(),
        (
            String::from_str(&e, "Shares"),
            String::from_str(&e, "SHR"),
            &underlying,
            2u32,
        ),
    );
    let c = VaultClient::new(&e, &id);
    let shares = c.deposit(&250, &holder, &holder, &holder);
    assert_eq!(shares, 25_000);
    c.approve(&holder, &spender, &shares, &120);
    upgrade(&e, &id, &VAULT);
    assert_eq!(c.name(), String::from_str(&e, "Shares"));
    assert_eq!(c.symbol(), String::from_str(&e, "SHR"));
    assert_eq!(c.query_asset(), underlying);
    assert_eq!(c.balance(&holder), shares);
    assert_eq!(c.total_supply(), shares);
    assert_eq!(c.total_assets(), 250);
    assert_eq!(c.allowance(&holder, &spender), shares);
    assert_eq!(c.redeem(&shares, &holder, &holder, &spender), 250);
    assert_eq!(c.total_assets(), 0);
    assert_eq!(c.balance(&holder), 0);
    assert_eq!(
        soroban_sdk::token::Client::new(&e, &underlying).balance(&holder),
        100_000
    );
}

#[test]
fn enumeration_approval_and_royalty_are_still_usable_by_the_new_collection() {
    let e = environment();
    e.mock_all_auths();
    let holder = Address::generate(&e);
    let broker = Address::generate(&e);
    let artist = Address::generate(&e);
    let id = e.register(
        previous("collectible", &COLLECTIBLE).as_slice(),
        (
            String::from_str(&e, "ipfs://test/"),
            String::from_str(&e, "Art"),
            String::from_str(&e, "ART"),
            &holder,
        ),
    );
    let c = NftClient::new(&e, &id);
    let nft = c.mint_with_royalty(&holder, &artist, &500);
    let second = c.mint(&holder);
    c.approve(&holder, &broker, &nft, &150);
    let uri = c.token_uri(&nft);
    upgrade(&e, &id, &COLLECTIBLE);
    assert_eq!(c.total_supply(), 2);
    assert_eq!(c.token_uri(&nft), uri);
    assert_eq!(c.name(), String::from_str(&e, "Art"));
    assert_eq!(c.balance(&holder), 2);
    assert_eq!(c.owner_of(&nft), holder);
    assert_eq!(c.get_approved(&nft), Some(broker.clone()));
    assert_eq!(c.royalty_info(&nft, &1000), (artist.clone(), 50));
    c.transfer_from(&broker, &holder, &artist, &nft);
    assert_eq!(c.owner_of(&nft), artist);
    assert_eq!(c.get_approved(&nft), None);
    assert_eq!(c.get_owner_token_id(&holder, &0), second);
    assert_eq!(c.get_owner_token_id(&artist, &0), nft);
    assert_eq!(c.mint(&holder), second + 1);
}
