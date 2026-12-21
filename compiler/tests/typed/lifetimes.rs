//! A precise lifetime permission cannot be used to alter the value.
use crate::{diagnostic, model, proof_error};

const CHECK: &str = r#"
#[contract]
pub struct Lookup;
#[contractimpl]
impl Lookup {
    pub fn get(env: Env, account: Address) -> u32
        reads { persistent[account] }
        modifies { env.storage().persistent().extend_ttl(&account, 100, 200) }
        ensures { persistent[account] == old(persistent[account]) }
        ensures { result == old(persistent[account]).unwrap_or(0) }
    {
        let records = env.storage().persistent();
        if let Some(value) = records.get::<_, u32>(&account) {
            records.extend_ttl(&account, 100, 200);
            value
        } else {
            0
        }
    }
}
"#;

#[test]
fn a_conditional_refresh_keeps_the_value_and_the_option_tag() {
    let source = model(CHECK);
    assert!(source.contains("claim_get_0"), "{source}");
}

#[test]
fn changing_just_the_lifetime_threshold_is_rejected() {
    let wrong = CHECK.replace(
        "records.extend_ttl(&account, 100",
        "records.extend_ttl(&account, 99",
    );
    let err = proof_error(&wrong);
    assert!(err.contains("modifies"), "{err}");
    assert!(err.contains("Unexpected lifetime extension"), "{err}");
    assert!(!err.contains("Unexpected write"), "{err}");
}

#[test]
fn changing_just_the_extension_period_is_rejected() {
    let wrong = CHECK.replace(
        "records.extend_ttl(&account, 100, 200)",
        "records.extend_ttl(&account, 100, 300)",
    );
    let err = proof_error(&wrong);
    assert!(err.contains("modifies"), "{err}");
}

#[test]
fn lifetime_permission_cannot_rewrite_even_the_same_value() {
    let wrong = CHECK.replace(
        "records.extend_ttl(&account, 100, 200);",
        "records.set(&account, &value);",
    );
    let err = proof_error(&wrong);
    assert!(err.contains("modifies"), "{err}");
}

#[test]
fn extending_another_accounts_record_is_rejected() {
    let wrong = CHECK
        .replace("account: Address", "account: Address, other: Address")
        .replace("records.extend_ttl(&account", "records.extend_ttl(&other");
    let err = proof_error(&wrong);
    assert!(err.contains("modifies"), "{err}");
}

#[test]
fn a_temporary_lease_cannot_be_mistaken_for_a_persistent_one() {
    let wrong = CHECK.replace("records.extend_ttl", "env.storage().temporary().extend_ttl");
    let err = proof_error(&wrong);
    assert!(err.contains("modifies"), "{err}");
}

#[test]
fn removing_an_entry_is_not_a_lifetime_refresh() {
    let wrong = CHECK
        .replace(
            "records.extend_ttl(&account, 100, 200);",
            "records.remove(&account);",
        )
        .replace(
            "ensures { persistent[account] == old(persistent[account]) }",
            "",
        );
    let err = proof_error(&wrong);
    assert!(err.contains("modifies"), "{err}");
}

#[test]
fn the_v2_extension_binds_the_minimum_and_maximum() {
    let source = model(&CHECK.replace(
        "extend_ttl(&account, 100, 200)",
        "extend_ttl_with_limits(&account, 200, 50, 150)",
    ));
    assert!(source.contains("claim_get_0"), "{source}");
}

#[test]
fn instance_lifetime_still_requires_a_host_permission() {
    let err = diagnostic(&CHECK.replace(
        "env.storage().persistent().extend_ttl(&account, 100, 200)",
        "env.storage().instance().extend_ttl(100, 200)",
    ));
    assert!(err.contains("storage key"), "{err}");
}

#[test]
fn changing_the_maximum_of_a_limited_extension_is_rejected() {
    let limited = CHECK.replace(
        "extend_ttl(&account, 100, 200)",
        "extend_ttl_with_limits(&account, 200, 50, 150)",
    );
    let wrong = limited.replace(
        "records.extend_ttl_with_limits(&account, 200, 50, 150)",
        "records.extend_ttl_with_limits(&account, 200, 50, 151)",
    );
    let err = proof_error(&wrong);
    assert!(err.contains("modifies"), "{err}");
    assert!(err.contains("extend_ttl_with_limits"), "{err}");
}

#[test]
fn the_missing_permission_hint_names_the_narrow_operation() {
    let missing = CHECK.replace(
        "modifies { env.storage().persistent().extend_ttl(&account, 100, 200) }",
        "",
    );
    let err = proof_error(&missing);
    assert!(err.contains("Missing modifies rule"), "{err}");
    assert!(err.contains("extend_ttl"), "{err}");
}
