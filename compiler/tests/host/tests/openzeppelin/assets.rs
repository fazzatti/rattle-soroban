use super::{
    asset,
    surface::{setup, Proxy},
};
use soroban_sdk::{testutils::Address as _, token, Address, BytesN, Env, String, Symbol};

fn label(e: &Env) -> String {
    String::from_str(e, "Participation")
}
fn ticker(e: &Env) -> String {
    String::from_str(e, "UNIT")
}
fn uri(e: &Env) -> String {
    String::from_str(e, "ipfs://collection/")
}

#[test]
fn the_allowlist_opens_transfers_to_a_new_recipient() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let to = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "fungible_allowlist_example",
        (label(&e), ticker(&e), &admin, &manager, 200i128),
    );
    assert!(!p.invoke::<bool>("allowed", (&to,)));
    p.invoke::<()>("allow_user", (&to, &manager));
    p.invoke::<()>("transfer", (&admin, &to, 30i128));
    assert_eq!(p.invoke::<i128>("balance", (&to,)), 30);
}

#[test]
fn the_blocklist_closes_transfers_for_a_specific_address() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let to = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "fungible_blocklist_example",
        (label(&e), ticker(&e), &admin, &manager, 200i128),
    );
    assert!(!p.invoke::<bool>("blocked", (&to,)));
    p.invoke::<()>("block_user", (&to, &manager));
    assert!(p.invoke::<bool>("blocked", (&to,)));
    assert!(!p.invoke::<bool>("blocked", (&admin,)));
}

#[test]
fn capped_token_can_issue_exactly_its_limit() {
    let e = setup();
    let p = Proxy::new(&e, "fungible_capped_example", (100i128,));
    assert_eq!(p.invoke::<i128>("cap", ()), 100);
    p.invoke::<()>("mint", (Address::generate(&e), 100i128));
    assert_eq!(p.invoke::<i128>("total_supply", ()), 100);
}

#[test]
fn pausing_a_token_preserves_the_supply() {
    let e = setup();
    let owner = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "fungible_pausable_example",
        (label(&e), ticker(&e), &owner, 500i128),
    );
    p.invoke::<()>("pause", (&owner,));
    assert!(p.invoke::<bool>("paused", ()));
    p.invoke::<()>("unpause", (&owner,));
    assert_eq!(p.invoke::<i128>("total_supply", ()), 500);
}

#[test]
fn an_airdrop_prefunds_the_distributor_without_spending_a_claim() {
    let e = setup();
    let treasury = Address::generate(&e);
    let id = asset(&e, &treasury);
    let p = Proxy::new(
        &e,
        "fungible_merkle_airdrop_example",
        (BytesN::from_array(&e, &[3; 32]), &id, 1_000i128, &treasury),
    );
    assert!(!p.invoke::<bool>("is_claimed", (7u32,)));
    assert_eq!(token::Client::new(&e, &id).balance(&p.target), 1_000);
}

#[test]
fn the_generic_asset_admin_preserves_the_sac_id() {
    let e = setup();
    let id = asset(&e, &Address::generate(&e));
    let chief = BytesN::from_array(&e, &[7; 32]);
    let operator = BytesN::from_array(&e, &[9; 32]);
    let p = Proxy::new(
        &e,
        "sac_admin_generic_example",
        (&id, chief, operator, 100i128, 0i128),
    );
    assert_eq!(p.invoke::<Address>("get_sac_address", ()), id);
}

#[test]
fn the_sac_wrapper_manager_can_mint_through_the_adapter() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let id = asset(&e, &admin);
    let p = Proxy::new(&e, "sac_admin_wrapper_example", (&admin, &manager, &id));
    token::StellarAssetClient::new(&e, &id).set_admin(&p.target);
    p.invoke::<()>("mint", (&manager, 55i128, &manager));
    assert_eq!(token::Client::new(&e, &id).balance(&manager), 55);
}

#[test]
fn nft_role_grants_permit_an_explicit_token_id() {
    let e = setup();
    let admin = Address::generate(&e);
    let minter = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "nft_access_control_example",
        (uri(&e), label(&e), ticker(&e), &admin),
    );
    p.invoke::<()>("grant_role", (&minter, Symbol::new(&e, "minter"), &admin));
    p.invoke::<()>("mint", (&admin, 64u32, &minter));
    assert_eq!(p.invoke::<Address>("owner_of", (64u32,)), admin);
}

#[test]
fn a_consecutive_nft_range_ends_at_the_requested_count() {
    let e = setup();
    let owner = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "nft_consecutive_example",
        (uri(&e), label(&e), ticker(&e), &owner),
    );
    let last = p.invoke::<u32>("mint_range", (&owner, 3u32));
    assert_eq!(last, 2);
    assert_eq!(p.invoke::<Address>("owner_of", (last,)), owner);
    assert_eq!(p.invoke::<u32>("balance", (&owner,)), 3);
}

#[test]
fn nft_enumeration_finds_the_minted_token() {
    let e = setup();
    let owner = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "nft_enumerable_example",
        (uri(&e), label(&e), ticker(&e), &owner),
    );
    let token = p.invoke::<u32>("mint", (&owner,));
    assert_eq!(p.invoke::<u32>("get_owner_token_id", (&owner, 0u32)), token);
    assert_eq!(p.invoke::<u32>("total_supply", ()), 1);
}

#[test]
fn a_sale_quotes_royalties_through_a_tuple_return() {
    let e = setup();
    let owner = Address::generate(&e);
    let artist = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "nft_royalties_example",
        (uri(&e), label(&e), ticker(&e), &owner, &artist),
    );
    let id = p.invoke::<u32>("mint_with_royalty", (&owner, &artist, 500u32));
    assert_eq!(
        p.invoke::<(Address, i128)>("royalty_info", (id, 1_000i128)),
        (artist, 50)
    );
}

#[test]
fn sequential_minting_allocates_distinct_adjacent_ids() {
    let e = setup();
    let owner = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "nft_sequential_minting_example",
        (uri(&e), label(&e), ticker(&e), &owner),
    );
    let first = p.invoke::<u32>("mint", (&owner,));
    assert_eq!(p.invoke::<u32>("mint", (&owner,)), first + 1);
}

#[test]
fn linear_vesting_releases_half_of_the_allocation_at_midpoint() {
    let e = setup();
    let receiver = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "vesting_wallet_linear_example",
        (&receiver, 500u64, 1000u64, 0u64),
    );
    let id = asset(&e, &p.target);
    assert_eq!(p.invoke::<i128>("vested_amount", (&id, 1_000u64)), 50_000);
    assert_eq!(p.invoke::<i128>("release", (&id,)), 50_000);
    assert_eq!(token::Client::new(&e, &id).balance(&receiver), 50_000);
}

#[test]
fn stepped_vesting_waits_for_a_complete_month() {
    let e = setup();
    let receiver = Address::generate(&e);
    let month = 30u64 * 24 * 60 * 60;
    let p = Proxy::new(
        &e,
        "vesting_wallet_monthly_steps_example",
        (&receiver, 500u64, 2 * month, 0u64),
    );
    let id = asset(&e, &p.target);
    assert_eq!(p.invoke::<i128>("vested_amount", (&id, 500 + month - 1)), 0);
    assert_eq!(
        p.invoke::<i128>("vested_amount", (&id, 500 + month)),
        50_000
    );
}
