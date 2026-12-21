//! Install policies through real account rules. Only the signatures for this
//! configuration flow are mocked. Policy and account code both run as Wasm.
use super::{
    asset, reference,
    surface::{setup, Proxy},
};
use soroban_sdk::{
    contracttype, map,
    testutils::{Address as _, MuxedAddress as _},
    vec, Address, Bytes, BytesN, Env, IntoVal, Map, MuxedAddress, String, Val, Vec,
};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
enum Signer {
    Delegated(Address),
    External(Address, Bytes),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
enum ContextRuleType {
    Default,
    CallContract(Address),
    CreateContract(BytesN<32>),
    CreateContractExternalRef(Address, String),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
struct ContextRule {
    context_type: ContextRuleType,
    id: u32,
    name: String,
    policies: Vec<Address>,
    policy_ids: Vec<u32>,
    signer_ids: Vec<u32>,
    signers: Vec<Signer>,
    valid_until: Option<u32>,
}

#[derive(Clone)]
#[contracttype]
struct SimpleThresholdAccountParams {
    threshold: u32,
}

#[derive(Clone)]
#[contracttype]
struct WeightedThresholdAccountParams {
    signer_weights: Map<Signer, u32>,
    threshold: u32,
}

#[derive(Clone)]
#[contracttype]
struct RecipientGuardAccountParams {
    recipients: Vec<MuxedAddress>,
}

#[derive(Clone)]
#[contracttype]
struct SpendingLimitAccountParams {
    period_ledgers: u32,
    spending_limit: i128,
}

#[derive(Clone, Debug, PartialEq)]
#[contracttype]
struct SpendingLimitData {
    bucket_width: u32,
    buckets: Vec<i128>,
    latest_bucket: u32,
    period_ledgers: u32,
    spending_limit: i128,
}

#[derive(Clone, Debug, PartialEq)]
#[contracttype]
struct SocialRecoveryAccountParams {
    delay_ledgers: u32,
    expiry_ledgers: u32,
    guardians: Vec<Address>,
    threshold: u32,
}

fn owner(e: &Env) -> Signer {
    Signer::Delegated(Address::generate(e))
}
fn account(e: &Env) -> Proxy<'_> {
    let signers = vec![e, owner(e)];
    Proxy::new(
        e,
        "multisig_account_example",
        (
            String::from_str(e, "owner"),
            signers,
            Map::<Address, Val>::new(e),
        ),
    )
}

#[test]
fn account_factory_derives_the_same_address_for_prediction_and_deployment() {
    let e = setup();
    let code = e
        .deployer()
        .upload_contract_wasm(reference("multisig_account_example").as_slice());
    let factory = Proxy::new(&e, "multisig_account_factory_example", (&code,));
    assert_eq!(
        factory.invoke::<BytesN<32>>("pinned_account_wasm_hash", ()),
        code
    );
    let signers = vec![&e, owner(&e)];
    let policies = Map::<Address, Val>::new(&e);
    let name = String::from_str(&e, "account");
    let args = (&name, &signers, &policies, 3u32);
    let expected: Address = factory.invoke("predict_address", args);
    let deployed: Address = factory.invoke("deploy", args);
    assert_eq!(deployed, expected);
    let proxy = Proxy::for_target(&e, "multisig_account_example", &deployed);
    assert_eq!(proxy.invoke::<u32>("get_context_rules_count", ()), 1);
    let rule: ContextRule = proxy.invoke("get_context_rule", (0u32,));
    assert_eq!(rule.signers, signers);
    assert_eq!(rule.name, name);
}

#[test]
fn a_two_of_two_policy_is_installed_for_the_initial_rule() {
    let e = setup();
    let policy = Proxy::new(&e, "multisig_threshold_policy_example", ());
    let signers = vec![&e, owner(&e), owner(&e)];
    let params = SimpleThresholdAccountParams { threshold: 2 };
    let policies: Map<Address, Val> = map![&e, (policy.target.clone(), params.into_val(&e))];
    let account = Proxy::new(
        &e,
        "multisig_account_example",
        (String::from_str(&e, "both"), signers, policies),
    );
    assert_eq!(
        policy.invoke::<u32>("get_threshold", (0u32, &account.target)),
        2
    );
}

#[test]
fn a_weighted_policy_preserves_structured_signer_keys() {
    let e = setup();
    let policy = Proxy::new(&e, "multisig_weighted_threshold_policy_example", ());
    let first = owner(&e);
    let second = owner(&e);
    let signers = vec![&e, first.clone(), second.clone()];
    let weights = map![&e, (first, 3u32), (second, 1u32)];
    let params = WeightedThresholdAccountParams {
        threshold: 3,
        signer_weights: weights.clone(),
    };
    let policies: Map<Address, Val> = map![&e, (policy.target.clone(), params.into_val(&e))];
    let account = Proxy::new(
        &e,
        "multisig_account_example",
        (String::from_str(&e, "weighted"), signers, policies),
    );
    let rule: ContextRule = account.invoke("get_context_rule", (0u32,));
    assert_eq!(
        policy.invoke::<u32>("get_threshold", (0u32, &account.target)),
        3
    );
    assert_eq!(
        policy.invoke::<Map<Signer, u32>>("get_signer_weights", (rule, &account.target)),
        weights
    );
}

#[test]
fn recipient_guard_preserves_the_muxed_destination_on_a_token_rule() {
    let e = setup();
    let policy = Proxy::new(&e, "multisig_recipient_guard_policy_example", ());
    let account = account(&e);
    let token = asset(&e, &account.target);
    let recipients = vec![&e, MuxedAddress::new(Address::generate(&e), 321)];
    let params = RecipientGuardAccountParams {
        recipients: recipients.clone(),
    };
    let policies: Map<Address, Val> = map![&e, (policy.target.clone(), params.into_val(&e))];
    let rule: ContextRule = account.invoke(
        "add_context_rule",
        (
            ContextRuleType::CallContract(token),
            String::from_str(&e, "recipients"),
            None::<u32>,
            vec![&e, owner(&e)],
            policies,
        ),
    );
    assert_eq!(
        policy.invoke::<Vec<MuxedAddress>>("get_recipients", (rule.id, &account.target)),
        recipients
    );
}

#[test]
fn a_new_spending_rule_starts_with_its_full_allowance() {
    let e = setup();
    let policy = Proxy::new(&e, "multisig_spending_limit_policy_example", ());
    let account = account(&e);
    let token = asset(&e, &account.target);
    let params = SpendingLimitAccountParams {
        period_ledgers: 720,
        spending_limit: 1_000_000,
    };
    let policies: Map<Address, Val> =
        map![&e, (policy.target.clone(), params.clone().into_val(&e))];
    let rule: ContextRule = account.invoke(
        "add_context_rule",
        (
            ContextRuleType::CallContract(token),
            String::from_str(&e, "limit"),
            None::<u32>,
            vec![&e, owner(&e)],
            policies,
        ),
    );
    let limit: SpendingLimitData =
        policy.invoke("get_spending_limit_data", (rule.id, &account.target));
    assert_eq!(limit.period_ledgers, params.period_ledgers);
    assert_eq!(limit.spending_limit, params.spending_limit);
    assert_eq!(
        policy.invoke::<i128>("get_spent_in_period", (rule.id, &account.target)),
        0
    );
}

#[test]
fn recovery_rule_on_self_preserves_guardian_quorum_and_expiry() {
    let e = setup();
    let policy = Proxy::new(&e, "multisig_social_recovery_policy_example", ());
    let account = account(&e);
    let params = SocialRecoveryAccountParams {
        delay_ledgers: 17_280,
        expiry_ledgers: 120_960,
        guardians: vec![&e, Address::generate(&e), Address::generate(&e)],
        threshold: 2,
    };
    let policies: Map<Address, Val> =
        map![&e, (policy.target.clone(), params.clone().into_val(&e))];
    let rule: ContextRule = account.invoke(
        "add_context_rule",
        (
            ContextRuleType::CallContract(account.target.clone()),
            String::from_str(&e, "recovery"),
            None::<u32>,
            Vec::<Signer>::new(&e),
            policies,
        ),
    );
    assert_eq!(
        policy.invoke::<SocialRecoveryAccountParams>("get_config", (rule.id, &account.target)),
        params
    );
}

#[test]
fn webauthn_canonicalization_excludes_the_credential_id() {
    let e = setup();
    let policy = Proxy::new(&e, "multisig_webauthn_verifier_example", ());
    let signer = p256::ecdsa::SigningKey::from_slice(&[23; 32]).unwrap();
    let key = Bytes::from_slice(
        &e,
        signer.verifying_key().to_encoded_point(false).as_bytes(),
    );
    let mut tagged = key.clone();
    tagged.extend_from_array(&[7; 32]);
    assert_eq!(policy.invoke::<Bytes>("canonicalize_key", (tagged,)), key);
}
