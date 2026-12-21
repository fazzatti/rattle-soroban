//! Registry, configuration and factory boundaries only. The Rattle adapters
//! leave confidential proof verification to the external verifier.
use super::{
    asset, reference,
    surface::{setup, Proxy},
};
use soroban_sdk::{bytesn, contracttype, symbol_short, testutils::Address as _, Address, BytesN};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
struct ComplianceConfig {
    policy: Option<Address>,
    sac_passthrough: bool,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
struct PermissionedConfig {
    approver: Option<Address>,
    auditor_id: u32,
}

#[test]
fn factory_predicts_and_deploys_a_working_allowlist() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let user = Address::generate(&e);
    let token = e
        .deployer()
        .upload_contract_wasm(reference("confidential_compliant_token_example").as_slice());
    let list = e
        .deployer()
        .upload_contract_wasm(reference("confidential_allowlist_policy_example").as_slice());
    let factory = Proxy::new(&e, "confidential_factory_example", (token, list));
    let predicted: Address = factory.invoke("predict_allowlist_address", (&admin, &manager, 7u32));
    let deployed: Address = factory.invoke("deploy_allowlist", (&admin, &manager, 7u32));
    assert_eq!(predicted, deployed);
    let policy = Proxy::for_target(&e, "confidential_allowlist_policy_example", &deployed);
    assert!(!policy.invoke::<bool>("allowed", (&user,)));
    policy.invoke::<()>("allow", (&user, &manager));
    assert!(policy.invoke::<bool>("allowed", (&user,)));
}

// G = (1, y) in the registry's 64-byte uncompressed big-endian encoding.
fn generator(e: &soroban_sdk::Env) -> BytesN<64> {
    bytesn!(e,0x00000000000000000000000000000000000000000000000000000000000000010000000000000002cf135e7506a45d632d270d45f1181294833fc48d823f272c)
}

#[test]
fn auditor_round_trips_the_public_grumpkin_generator() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let auditor = Proxy::new(&e, "confidential_auditor_example", (&admin, &manager));
    let point = generator(&e);
    auditor.invoke::<()>("register_key", (3u32, &point, &manager));
    assert_eq!(auditor.invoke::<BytesN<64>>("get_key", (3u32,)), point);
}

#[test]
fn verifier_registry_exposes_the_assigned_manager() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let p = Proxy::new(&e, "confidential_verifier_example", (&admin, &manager));
    let role = symbol_short!("manager");
    assert_eq!(
        p.invoke::<Option<u32>>("has_role", (&manager, &role)),
        Some(0)
    );
    let next = Address::generate(&e);
    p.invoke::<()>("grant_role", (&next, &role, &admin));
    assert_eq!(p.invoke::<Address>("get_role_member", (&role, 1u32)), next);
}

#[test]
fn compliant_token_keeps_the_attached_eligibility_policy() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let underlying = asset(&e, &admin);
    let auditor = Proxy::new(&e, "confidential_auditor_example", (&admin, &manager));
    let verifier = Proxy::new(&e, "confidential_verifier_example", (&admin, &manager));
    let policy = Proxy::new(
        &e,
        "confidential_allowlist_policy_example",
        (&admin, &manager),
    );
    let config = ComplianceConfig {
        policy: Some(policy.target),
        sac_passthrough: false,
    };
    let token = Proxy::new(
        &e,
        "confidential_compliant_token_example",
        (
            &admin,
            &underlying,
            &verifier.target,
            &auditor.target,
            &config,
        ),
    );
    assert_eq!(
        token.invoke::<Option<ComplianceConfig>>("compliance_config", ()),
        Some(config)
    );
}

#[test]
fn permissioned_profile_exposes_approver_and_auditor_id() {
    let e = setup();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let underlying = asset(&e, &admin);
    let auditor = Proxy::new(&e, "confidential_auditor_example", (&admin, &manager));
    let verifier = Proxy::new(&e, "confidential_verifier_example", (&admin, &manager));
    let config = ComplianceConfig {
        policy: None,
        sac_passthrough: true,
    };
    auditor.invoke::<()>("register_key", (2u32, generator(&e), &manager));
    let permission = PermissionedConfig {
        approver: Some(manager),
        auditor_id: 2,
    };
    let token = Proxy::new(
        &e,
        "confidential_permissioned_token_example",
        (
            &admin,
            &underlying,
            &verifier.target,
            &auditor.target,
            &config,
            permission.auditor_id,
            &permission.approver,
        ),
    );
    assert_eq!(
        token.invoke::<Option<PermissionedConfig>>("permissioned_config", ()),
        Some(permission)
    );
}
