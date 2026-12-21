//! Use the Rust SDK's own macros and clients as an independent oracle.
//! These modules only exist in this integration test crate.
pub mod hello {
    include!(concat!(env!("OUT_DIR"), "/hello.rs"));
}
pub mod counter {
    include!(concat!(env!("OUT_DIR"), "/counter.rs"));
}
pub mod membership {
    include!(concat!(env!("OUT_DIR"), "/membership.rs"));
}
pub mod invoice {
    include!(concat!(env!("OUT_DIR"), "/invoice.rs"));
}
pub mod policy {
    include!(concat!(env!("OUT_DIR"), "/policy.rs"));
}
pub mod rwa {
    include!(concat!(env!("OUT_DIR"), "/rwa.rs"));

    #[test]
    fn the_old_issuer_key_enables_only_the_legacy_metadata() {
        use soroban_sdk::testutils::Address as _;
        let e = super::environment();
        let admin = Address::generate(&e);
        let manager = Address::generate(&e);
        let policy = Address::generate(&e);
        let id = super::rwa(&e, &admin, &manager, &policy);
        let token = ParticipationTokenClient::new(&e, &id);
        assert!(token.try_version().is_err());
        assert!(token.try_onchain_id().is_err());
        e.as_contract(&id, || {
            e.storage()
                .instance()
                .set(&symbol_short!("IssuerID"), &admin);
        });
        assert_eq!(token.version(), String::from_str(&e, "1"));
        assert_eq!(token.onchain_id(), admin);
    }
}
pub mod vault {
    include!(concat!(env!("OUT_DIR"), "/vault.rs"));
}
pub mod collectible {
    include!(concat!(env!("OUT_DIR"), "/collectible.rs"));
}

use super::support::*;
use soroban_sdk::{
    testutils::{Address as _, Events as _},
    xdr::ContractEventBody,
    Address, ContractExecutable, Env, String, Symbol,
};

fn only_event(e: &Env, id: &Address) -> ContractEventBody {
    let events = e.events().all().filter_by_contract(id);
    assert_eq!(events.events().len(), 1);
    events.events()[0].body.clone()
}

#[test]
fn sdk_and_wasm_hello_have_the_same_return_value() {
    let e = environment();
    let native = e.register(hello::HelloWorld, ());
    let wasm = e.register(HELLO.as_slice(), ());
    let sdk = hello::HelloWorldClient::new(&e, &native);
    let guest = hello::HelloWorldClient::new(&e, &wasm);
    assert_eq!(guest.hello(), sdk.hello());
    assert_eq!(sdk.hello(), String::from_str(&e, "Hello, World!"));
}

#[test]
fn sdk_and_wasm_counters_share_the_same_client_and_events() {
    let e = environment();
    let owner = Address::generate(&e);
    let native = e.register(counter::Counter, (&owner,));
    let wasm = e.register(COUNTER.as_slice(), (&owner,));
    let sdk = counter::CounterClient::new(&e, &native);
    let guest = counter::CounterClient::new(&e, &wasm);
    e.mock_all_auths();
    assert_eq!(guest.get(), sdk.get());
    assert_eq!(guest.increment(), sdk.increment());
    let actual = guest.restricted_increment();
    let body = only_event(&e, &wasm);
    assert_eq!(actual, sdk.restricted_increment());
    assert_eq!(body, only_event(&e, &native));
    assert_eq!(guest.restricted_get(), sdk.restricted_get());
}

#[test]
fn an_upgrade_reads_both_counters_and_the_owner_without_reinitialization() {
    let e = environment();
    let owner = Address::generate(&e);
    e.mock_all_auths();
    let old = checked(include_str!("../../../fixtures/legacy/counter.rt"));
    let id = e.register(old.as_slice(), (&owner,));
    let client = counter::CounterClient::new(&e, &id);
    assert_eq!(client.increment(), 1);
    assert_eq!(client.increment(), 2);
    assert_eq!(client.restricted_increment(), 1);
    let previous_event = only_event(&e, &id);
    let hash = e.deployer().upload_contract_wasm(COUNTER.as_slice());
    e.as_contract(&id, || {
        e.deployer()
            .update_current_contract(ContractExecutable::Wasm(hash))
    });
    assert_eq!(client.get(), 2);
    assert_eq!(client.restricted_get(), 1);
    assert_eq!(client.increment(), 3);
    assert_eq!(client.restricted_increment(), 2);
    assert_eq!(e.auths()[0].0, owner);
    let other = e.register(COUNTER.as_slice(), (&owner,));
    assert_eq!(
        counter::CounterClient::new(&e, &other).restricted_increment(),
        1
    );
    assert_eq!(previous_event, only_event(&e, &other));
}

#[test]
fn sdk_and_wasm_memberships_store_the_same_expiration_and_event() {
    let e = environment();
    let admin = Address::generate(&e);
    let member = Address::generate(&e);
    let native = e.register(membership::Membership, (&admin,));
    let wasm = e.register(MEMBERSHIP.as_slice(), (&admin,));
    let sdk = membership::MembershipClient::new(&e, &native);
    let guest = membership::MembershipClient::new(&e, &wasm);
    e.mock_all_auths();
    guest.grant(&member, &200);
    let body = only_event(&e, &wasm);
    sdk.grant(&member, &200);
    assert_eq!(body, only_event(&e, &native));
    let key = (Symbol::new(&e, "Expires"), &member);
    assert_eq!(
        e.as_contract(&native, || e.storage().persistent().get::<_, u32>(&key)),
        Some(200)
    );
    assert_eq!(
        e.as_contract(&wasm, || e.storage().persistent().get::<_, u32>(&key)),
        Some(200)
    );
    assert_eq!(guest.active(&member), sdk.active(&member));
    guest.revoke(&member);
    sdk.revoke(&member);
    assert!(!guest.active(&member));
    assert!(!sdk.active(&member));
}

#[test]
fn sdk_and_wasm_invoices_use_the_same_record_and_status_encoding() {
    let e = environment();
    let merchant = Address::generate(&e);
    let customer = Address::generate(&e);
    let currency = Address::generate(&e);
    let native = e.register(invoice::InvoiceBook, (&merchant, &currency));
    let wasm = invoice(&e, &merchant, &currency);
    let sdk = invoice::InvoiceBookClient::new(&e, &native);
    let guest = invoice::InvoiceBookClient::new(&e, &wasm);
    e.mock_all_auths();
    guest.create(&8, &customer, &250, &5000);
    let event = only_event(&e, &wasm);
    sdk.create(&8, &customer, &250, &5000);
    assert_eq!(event, only_event(&e, &native));
    let record = guest.get(&8);
    let expected = sdk.get(&8);
    assert_eq!(record.payer, expected.payer);
    assert_eq!(record.amount, expected.amount);
    assert_eq!(record.expiry, expected.expiry);
    assert!(record.status == invoice::Status::Open);
    sdk.cancel(&8);
    guest.cancel(&8);
    assert!(guest.get(&8).status == sdk.get(&8).status);
    assert!(guest.get(&8).status == invoice::Status::Cancelled);
}

#[test]
fn sdk_and_wasm_collectibles_use_nested_keys_and_the_same_uri() {
    let e = environment();
    let admin = Address::generate(&e);
    let holder = Address::generate(&e);
    let uri = String::from_str(&e, "https://example.org/");
    let name = String::from_str(&e, "Cards");
    let symbol = String::from_str(&e, "CARD");
    let native = e.register(collectible::Collectible, (&uri, &name, &symbol, &admin));
    let wasm = e.register(COLLECTIBLE.as_slice(), (&uri, &name, &symbol, &admin));
    let sdk = collectible::CollectibleClient::new(&e, &native);
    let guest = collectible::CollectibleClient::new(&e, &wasm);
    e.mock_all_auths();
    assert_eq!(guest.mint_range(&holder, &3), sdk.mint_range(&holder, &3));
    assert_eq!(guest.balance(&holder), sdk.balance(&holder));
    assert_eq!(guest.token_uri(&2), sdk.token_uri(&2));
    let key = (Symbol::new(&e, "Tokens"), (&holder, 2u32));
    assert_eq!(
        e.as_contract(&native, || e.storage().persistent().get::<_, u32>(&key)),
        Some(2)
    );
    assert_eq!(
        e.as_contract(&wasm, || e.storage().persistent().get::<_, u32>(&key)),
        Some(2)
    );
    assert_eq!(guest.royalty_info(&1, &1000), sdk.royalty_info(&1, &1000));
}

#[test]
fn sdk_and_wasm_vaults_agree_on_shares_and_nested_allowances() {
    let e = environment();
    e.mock_all_auths();
    let holder = Address::generate(&e);
    let spender = Address::generate(&e);
    let currency = asset(&e, &holder);
    let name = String::from_str(&e, "Vault Shares");
    let symbol = String::from_str(&e, "VLT");
    let native = e.register(vault::Vault, (&name, &symbol, &currency, 0u32));
    let wasm = e.register(VAULT.as_slice(), (&name, &symbol, &currency, 0u32));
    let sdk = vault::VaultClient::new(&e, &native);
    let guest = vault::VaultClient::new(&e, &wasm);
    assert_eq!(
        guest.deposit(&900, &holder, &holder, &holder),
        sdk.deposit(&900, &holder, &holder, &holder)
    );
    assert_eq!(guest.total_assets(), sdk.total_assets());
    assert_eq!(guest.balance(&holder), sdk.balance(&holder));
    guest.approve(&holder, &spender, &185, &500);
    sdk.approve(&holder, &spender, &185, &500);
    assert_eq!(
        guest.allowance(&holder, &spender),
        sdk.allowance(&holder, &spender)
    );
    let key = (Symbol::new(&e, "Allowance"), (&holder, &spender));
    assert_eq!(
        e.as_contract(&native, || e.storage().persistent().get::<_, i128>(&key)),
        Some(185)
    );
    assert_eq!(
        e.as_contract(&wasm, || e.storage().persistent().get::<_, i128>(&key)),
        Some(185)
    );
}

#[test]
fn sdk_and_wasm_participation_tokens_apply_the_same_policy() {
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let issuer = Address::generate(&e);
    let holder = Address::generate(&e);
    let name = String::from_str(&e, "Units");
    let symbol = String::from_str(&e, "UNT");
    let registry = e.register(policy::TransferPolicy, (&admin, &issuer));
    let native = e.register(
        rwa::ParticipationToken,
        (&name, &symbol, &admin, &manager, &registry, &registry),
    );
    let remote = policy(&e, &admin, &issuer);
    let wasm = e.register(
        RWA.as_slice(),
        (&name, &symbol, &admin, &manager, &remote, &remote),
    );
    let sdk_policy = policy::TransferPolicyClient::new(&e, &registry);
    let guest_policy = policy::TransferPolicyClient::new(&e, &remote);
    let sdk = rwa::ParticipationTokenClient::new(&e, &native);
    let guest = rwa::ParticipationTokenClient::new(&e, &wasm);
    sdk_policy.bind_token(&native, &admin);
    guest_policy.bind_token(&wasm, &admin);
    sdk_policy.set_eligibility(&holder, &1, &9000);
    guest_policy.set_eligibility(&holder, &1, &9000);
    assert_eq!(
        guest_policy.is_eligible(&holder),
        sdk_policy.is_eligible(&holder)
    );
    guest.mint(&holder, &300, &manager);
    let event = only_event(&e, &wasm);
    sdk.mint(&holder, &300, &manager);
    assert_eq!(event, only_event(&e, &native));
    assert_eq!(guest.balance(&holder), sdk.balance(&holder));
    assert_eq!(guest.total_supply(), sdk.total_supply());
    let key = (Symbol::new(&e, "Balance"), &holder);
    assert_eq!(
        e.as_contract(&native, || e.storage().persistent().get::<_, i128>(&key)),
        Some(300)
    );
    assert_eq!(
        e.as_contract(&wasm, || e.storage().persistent().get::<_, i128>(&key)),
        Some(300)
    );
}
