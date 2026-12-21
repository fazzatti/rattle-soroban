use super::surface::{setup, Proxy};
use soroban_sdk::{contracttype, testutils::Address as _, vec, Address, Bytes, BytesN, Vec};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
struct TransferLimit {
    limit_duration: u32,
    limit_value: i128,
}

#[test]
fn the_allow_policy_uses_the_token_and_country_as_its_key() {
    let e = setup();
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "compliance_country_allow",
        (Address::generate(&e), &manager),
    );
    p.invoke::<()>("add_allowed_country", (&token, 858u32, &manager));
    assert!(p.invoke::<bool>("is_country_allowed", (&token, 858u32)));
    assert!(!p.invoke::<bool>("is_country_allowed", (&token, 32u32)));
}

#[test]
fn restrictions_remain_independent_between_countries() {
    let e = setup();
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "compliance_country_restrict",
        (Address::generate(&e), &manager),
    );
    p.invoke::<()>("add_country_restriction", (&token, 32u32, &manager));
    assert!(p.invoke::<bool>("is_country_restricted", (&token, 32u32)));
    assert!(!p.invoke::<bool>("is_country_restricted", (&token, 858u32)));
}

#[test]
fn an_initial_lockup_can_be_set_by_the_manager() {
    let e = setup();
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "compliance_initial_lockup_period",
        (Address::generate(&e), &manager),
    );
    p.invoke::<()>("set_lockup_period", (&token, 8_000u32, &manager));
    assert_eq!(p.invoke::<u32>("get_lockup_period", (&token,)), 8_000);
}

#[test]
fn the_balance_limit_keeps_its_full_width() {
    let e = setup();
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "compliance_max_balance",
        (Address::generate(&e), &manager),
    );
    let amount = 1i128 << 84;
    p.invoke::<()>("set_max_balance", (&token, amount, &manager));
    assert_eq!(p.invoke::<i128>("get_max_balance", (&token,)), amount);
}

#[test]
fn changing_the_supply_limit_does_not_issue_tokens() {
    let e = setup();
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "compliance_supply_limit",
        (Address::generate(&e), &manager),
    );
    p.invoke::<()>("set_supply_limit", (&token, 4_000i128, &manager));
    assert_eq!(p.invoke::<i128>("get_supply_limit", (&token,)), 4_000);
    assert_eq!(p.invoke::<i128>("get_supply_count", (&token,)), 0);
}

#[test]
fn a_time_window_round_trips_through_a_vector_of_records() {
    let e = setup();
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "compliance_time_transfers_limits",
        (Address::generate(&e), &manager),
    );
    let entry = TransferLimit {
        limit_duration: 3600,
        limit_value: 50_000,
    };
    p.invoke::<()>("set_time_transfer_limit", (&token, &entry, &manager));
    assert_eq!(
        p.invoke::<Vec<TransferLimit>>("get_time_transfer_limits", (&token,)),
        vec![&e, entry]
    );
}

#[test]
fn a_whitelisted_recipient_is_specific_to_its_token() {
    let e = setup();
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let holder = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "compliance_transfer_allow",
        (Address::generate(&e), &manager),
    );
    p.invoke::<()>("allow_user", (&token, &holder, &manager));
    assert!(p.invoke::<bool>("is_user_allowed", (&token, &holder)));
    assert!(!p.invoke::<bool>("is_user_allowed", (Address::generate(&e), &holder)));
}

#[test]
fn an_issuer_can_bind_a_verifying_key_to_a_registry_and_topic() {
    let e = setup();
    let owner = Address::generate(&e);
    let p = Proxy::new(&e, "rwa_claim_issuer_example", (&owner,));
    let manager = Address::generate(&e);
    let topics = Proxy::new(
        &e,
        "rwa_claim_topics_and_issuers_example",
        (&owner, &manager),
    );
    topics.invoke::<()>("add_claim_topic", (7u32, &manager));
    topics.invoke::<()>("add_trusted_issuer", (&p.target, vec![&e, 7u32], &manager));
    let registry = topics.target;
    let signer = ed25519_dalek::SigningKey::from_bytes(&[15; 32]);
    let key = Bytes::from_slice(&e, signer.verifying_key().as_bytes());
    p.invoke::<()>("allow_key", (&key, &registry, 7u32));
    assert!(p.invoke::<bool>("is_key_allowed", (&key, &registry, 7u32)));
    assert!(!p.invoke::<bool>("is_key_allowed", (&key, &registry, 8u32)));
}

#[test]
fn a_claim_topic_selects_its_trusted_issuer() {
    let e = setup();
    let manager = Address::generate(&e);
    let issuer = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "rwa_claim_topics_and_issuers_example",
        (Address::generate(&e), &manager),
    );
    p.invoke::<()>("add_claim_topic", (15u32, &manager));
    p.invoke::<()>("add_trusted_issuer", (&issuer, vec![&e, 15u32], &manager));
    assert_eq!(
        p.invoke::<Vec<Address>>("get_claim_topic_issuers", (15u32,)),
        vec![&e, issuer]
    );
}

#[test]
fn a_new_identity_has_an_owner_and_no_claims() {
    let e = setup();
    let owner = Address::generate(&e);
    let p = Proxy::new(&e, "rwa_identity_example", (&owner,));
    assert_eq!(p.invoke::<Option<Address>>("get_owner", ()), Some(owner));
    assert!(p
        .invoke::<Vec<BytesN<32>>>("get_claim_ids_by_topic", (15u32,))
        .is_empty());
}

#[test]
fn the_verifier_uses_the_registered_registry_and_topic_directory() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let topics = Proxy::new(
        &e,
        "rwa_claim_topics_and_issuers_example",
        (&admin, &manager),
    );
    let registry = Proxy::new(&e, "rwa_identity_registry_example", (&admin, &manager));
    registry.invoke::<()>("bind_token", (&token, &manager));
    assert_eq!(
        registry.invoke::<Vec<Address>>("linked_tokens", ()),
        vec![&e, token]
    );
    let verifier = Proxy::new(
        &e,
        "rwa_identity_verifier_example",
        (&admin, &manager, &registry.target, &topics.target),
    );
    assert_eq!(
        verifier.invoke::<Address>("identity_registry_storage", ()),
        registry.target
    );
    assert_eq!(
        verifier.invoke::<Address>("claim_topics_and_issuers", ()),
        topics.target
    );
}

#[test]
fn the_compliance_registry_enumerates_a_newly_bound_token() {
    let e = setup();
    let manager = Address::generate(&e);
    let token = Address::generate(&e);
    let p = Proxy::new(
        &e,
        "rwa_compliance_example",
        (Address::generate(&e), &manager),
    );
    p.invoke::<()>("bind_token", (&token, &manager));
    assert_eq!(
        p.invoke::<Vec<Address>>("linked_tokens", ()),
        vec![&e, token]
    );
}
