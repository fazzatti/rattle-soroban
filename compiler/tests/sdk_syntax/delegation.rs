//! Two independent passes over the SDK's delegated signer list.
use crate::{contract, error, model, rejected};
use rattle_soroban::{compile, compile_unverified};

const BODY: &str = r#"
    use soroban_sdk::{auth::{Context, CustomAccountInterface}, crypto::Hash};
    #[contracttype] enum ModularAccountDataKey { Signer(Address) }
    #[contracterror] #[repr(u32)] pub enum Denial { NoSigner=17, Unknown=29 }
    #[contractimpl] impl Test {
        pub fn __constructor(env:Env, signers:Vec<Address>)
            // registration
        {
            for signer in signers.iter() {
                env.storage().persistent().set(&ModularAccountDataKey::Signer(signer), &());
            }
        }
    }
    #[contractimpl]
    impl CustomAccountInterface for Test {
        type Signature = ();
        type Error = Denial;
        fn __check_auth(env: Env, digest: Hash<32>, signature: (), contexts: Vec<Context>)
            -> Result<(), Self::Error>
            // verification
        {
            let approved = env.custom_account().get_delegated_signers();
            if approved.is_empty() { return Err(Denial::NoSigner); }
            for candidate in approved.iter() {
                if !env.storage().persistent().has(&ModularAccountDataKey::Signer(candidate.clone())) {
                    return Err(Denial::Unknown);
                }
            }
            for signer in approved.iter() {
                env.custom_account().delegate_auth(&signer);
            }
            Ok(())
        }
    }"#;

fn checked() -> String {
    let (registration, verification) =
        include_str!("../parity/stellar/rules/modular_account.rules")
            .strip_prefix("fn __constructor\n")
            .unwrap()
            .split_once("\n\nfn __check_auth\n")
            .unwrap();
    BODY.replace("// registration", registration)
        .replace("// verification", verification)
}

#[test]
fn two_ordered_passes_accept_only_registered_signers() {
    let source = checked();
    model(&source);
    model(&source.replace("persistent", "temporary"));
    model(&source.replace("persistent", "instance"));
    model(&source.replace("delegate_auth(&signer);", "delegate_auth(&signer)"));
    let reviewed = compile(&contract(&source), true).unwrap().wasm;
    assert_eq!(reviewed, compile_unverified(&contract(BODY)).unwrap().wasm);
}

#[test]
fn ordering_and_membership_are_required_by_the_specification() {
    for (from, to, message) in [
        ("signers().is_empty()", "signers().len() == 1", "traps_if"),
        (
            "signers().get_unchecked(i))].is_some()",
            "signers().get_unchecked(i))].is_none()",
            "ensures",
        ),
        (
            "delegate_auth(&env.custom_account().get_delegated_signers().get_unchecked(i))",
            "delegate_auth(&env.current_contract_address())",
            "authorizes",
        ),
        (
            "signers().get_unchecked(i))]",
            "signers().get_unchecked(0))]",
            "reads",
        ),
        (
            "delegate_auth(&env.custom_account().get_delegated_signers().get_unchecked(i))",
            "delegate_auth(&env.custom_account().get_delegated_signers().get_unchecked(0))",
            "authorizes",
        ),
    ] {
        let body = checked().replacen(from, to, 1);
        let err = rejected(&body);
        assert!(err.contains(message), "{from}: {err}");
    }
}

#[test]
fn rules_for_a_snapshot_require_the_sdk_observation_and_fresh_index() {
    for (from, to, message) in [
        (
            "0..env.custom_account().get_delegated_signers().len()",
            "0..contexts.len()",
            "get_delegated_signers",
        ),
        (
            "0..env.custom_account().get_delegated_signers().len()",
            "0..4",
            "final for",
        ),
        ("for i in 0..env", "for digest in 0..env", "fresh"),
        ("for i in 0..env", "for _ in 0..env", "final for"),
        ("authorizes {", "requires_auth {", "per-item"),
        ("for i in 0..env", "for i in 1..env", "final for"),
        (
            "authorizes {\n    for i in",
            "authorizes {\n    for j in",
            "same range",
        ),
    ] {
        let err = error(&checked().replacen(from, to, 1));
        assert!(err.contains(message), "{from}: {err}");
    }
}

#[test]
fn each_position_requires_one_authorization() {
    let source = checked();
    let call = "env.custom_account().delegate_auth(&env.custom_account().get_delegated_signers().get_unchecked(i))";
    let duplicate = source.replace(call, &format!("{call}; {call}"));
    let (prefix, tail) = source.split_once("authorizes {").unwrap();
    let (_, body) = tail.split_once("let approved =").unwrap();
    let missing = format!("{prefix}{{ let approved ={body}");
    for rules in [duplicate, missing] {
        let err = rejected(&rules);
        assert!(err.contains("authorizes"), "{err}");
    }
}

#[test]
fn forwarding_first_is_unsafe_even_when_each_pass_uses_the_right_addresses() {
    let source = checked();
    let validation = source.find("for candidate in").unwrap();
    let delegation = source.find("for signer in approved").unwrap();
    let end = source.find("Ok(())").unwrap();
    let swapped = format!(
        "{}{}{}{}",
        &source[..validation],
        &source[delegation..end],
        &source[validation..delegation],
        &source[end..]
    );
    let body = contract(&swapped);
    compile_unverified(&body).unwrap();
    let err = compile(&body, true)
        .err()
        .expect("forwarded before checking membership");
    assert!(err.contains("delegated-signer"), "{err}");
}

#[test]
fn no_calls_or_storage_changes_can_interrupt_the_validation_pass() {
    for (from, to) in [
        ("if approved.is_empty()", "if approved.len() == 1"),
        ("return Err(Denial::NoSigner)", "return Ok(())"),
        ("return Err(Denial::Unknown)", "return Ok(())"),
        ("!env.storage()", "env.storage()"),
        (
            "for signer in approved.iter()",
            "for signer in env.custom_account().get_delegated_signers().iter()",
        ),
        (
            "for signer in approved.iter()",
            "env.storage().persistent().set(&1u32,&()); for signer in approved.iter()",
        ),
        (
            "if !env.storage()",
            "env.custom_account().delegate_auth(&candidate); if !env.storage()",
        ),
        (
            "delegate_auth(&signer);",
            "delegate_auth(&env.current_contract_address());",
        ),
        (
            "delegate_auth(&signer);",
            "delegate_auth(&signer); env.custom_account().delegate_auth(&signer);",
        ),
        (
            "for signer in approved.iter()",
            "for signer in approved.iter().rev()",
        ),
        ("Ok(())", "Err(Denial::NoSigner)"),
    ] {
        let source = contract(&checked().replace(from, to));
        compile_unverified(&source).unwrap();
        let why = compile(&source, true)
            .err()
            .expect("invalid delegated signer loop proved");
        assert!(why.contains("delegated-signer"), "{from}: {why}");
    }
}
