//! A terminal vector loop has a separate proof for an arbitrary item.
use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{compile, compile_unverified, verifier::verify};

const ADD: &str = r#"
#[persistent] static Count:Table<Address,u32>;

#[contract]
pub fn add(admin: Address, accounts: Vec<Address>)
    requires_auth { admin }
    modifies { for i in 0..accounts.len() { Count[accounts[i]] } }
    ensures { for i in 0..accounts.len() {
        Count[accounts[i]] == old(Count[accounts[i]]) + 1
    } }
{
    admin.require_auth();
    for i in 0..accounts.len() {
        let who = accounts.get_unchecked(i);
        Count.set(who, Count.get_or(who,0) + 1);
    }
}
"#;

#[test]
fn an_arbitrary_item_step_is_verified_and_lifted_from_wasm() {
    let proof = model(ADD);
    assert!(proof.contains("frame_add"));
    assert!(proof.contains("each_claim_add_0"), "{proof}");
}

#[test]
fn the_step_proof_catches_a_wrong_increment() {
    let err = proof_error(&ADD.replace("Count.get_or(who,0) + 1", "Count.get_or(who,0) + 2"));
    assert!(
        err.contains("ensures") && err.contains("Iteration"),
        "{err}"
    );
}

#[test]
fn the_entry_proof_checks_authorization_even_for_an_empty_batch() {
    let err = proof_error(&ADD.replace("admin.require_auth();", ""));
    assert!(err.contains("requires_auth"), "{err}");
}

#[test]
fn replay_rejects_a_modified_loop_body() {
    let verification = compile(&contract(ADD), true).unwrap().checks.unwrap();
    let other = compile_unverified(&contract(
        &ADD.replace("Count.get_or(who,0) + 1", "Count.get_or(who,0) + 2"),
    ))
    .unwrap();
    let err = verify(&other.wasm, &verification.contracts, None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("differs from the canonical module"), "{err}");
}

#[test]
fn an_item_specification_cannot_change_the_range() {
    let err = diagnostic(&ADD.replacen("0..accounts.len()", "0..1", 1));
    assert!(err.contains("same range"), "{err}");
}

#[test]
fn a_real_method_with_a_similar_name_cannot_shadow_the_item_theorem() {
    let text = model(&format!(
        "{ADD}\n#[contract] pub fn each_add() -> u32 ensures {{ result == 7 }} {{ 7 }}"
    ));
    assert!(text.contains("pub fn each_claim_add_0("), "{text}");
    assert!(text.contains("pub fn claim_each_add_0("), "{text}");
}

#[test]
fn an_explicit_read_frame_checks_each_record_in_the_step() {
    let text = model(&ADD.replace(
        "    modifies",
        "    reads { for i in 0..accounts.len() { Count[accounts[i]] } }\n    modifies",
    ));
    assert!(text.contains("each_claim_add_0"));
}

#[test]
fn accessing_the_wrong_record_fails_even_with_an_empty_entry_read_frame() {
    let source = ADD.replace(
        "    modifies",
        "    reads {}\n    reads { for i in 0..accounts.len() { Count[admin] } }\n    modifies",
    );
    let err = proof_error(&source);
    assert!(err.contains("reads") && err.contains("Iteration"), "{err}");
}

#[test]
fn a_different_address_cannot_be_incremented_by_the_step() {
    let err = proof_error(&ADD.replace(
        "Count.set(who,",
        "Count.set(admin, Count.get_or(admin, 0)); Count.set(who,",
    ));
    assert!(
        err.contains("modifies") && err.contains("Iteration"),
        "{err}"
    );
}

#[test]
fn the_step_cannot_assume_distinct_recipients() {
    let err = proof_error(&ADD.replace("old(Count[accounts[i]]) + 1", "1"));
    assert!(
        err.contains("ensures") && err.contains("Iteration"),
        "{err}"
    );
}

#[test]
fn per_item_rules_need_a_public_unit_return() {
    let err = diagnostic(&ADD.replace("accounts: Vec<Address>)", "accounts: Vec<Address>) -> u32"));
    assert!(err.contains("public unit method"), "{err}");
}

#[test]
fn a_loop_over_a_temporary_vector_cannot_supply_the_tail_range() {
    let err = diagnostic(&ADD.replace("accounts.len()", "copy.len()").replace(
        "admin.require_auth();",
        "admin.require_auth(); let copy=accounts;",
    ));
    assert!(err.contains("vector argument"), "{err}");
}

#[test]
fn a_nonzero_loop_start_would_skip_items() {
    let err = diagnostic(&ADD.replace("0..accounts", "1..accounts"));
    assert!(err.contains("0..items.len()"), "{err}");
}

#[test]
fn an_index_cannot_replace_an_input() {
    let err = diagnostic(&ADD.replace("for i in", "for admin in"));
    assert!(err.contains("fresh name"), "{err}");
}

#[test]
fn an_index_cannot_replace_a_storage_key() {
    let err = diagnostic(&ADD.replace("for i in", "for Count in"));
    assert!(err.contains("reserved local Count"), "{err}");
}

#[test]
fn an_index_cannot_replace_the_result_marker() {
    let err = diagnostic(&ADD.replace("for i in", "for result in"));
    assert!(err.contains("reserved local result"), "{err}");
}

#[test]
fn an_index_cannot_be_mutable() {
    let err = diagnostic(&ADD.replace("for i in", "for mut i in"));
    assert!(err.contains("immutable index"), "{err}");
}

#[test]
fn item_rules_do_not_imply_authorization_for_an_empty_batch() {
    let err = diagnostic(&ADD.replace(
        "requires_auth { admin }",
        "requires_auth { for i in 0..accounts.len() { admin } }",
    ));
    assert!(err.contains("not a per-item rule"), "{err}");
}

#[test]
fn per_item_effects_do_not_allow_let_bindings() {
    let err = diagnostic(&ADD.replace(
        "{ Count[accounts[i]] }",
        "{ let a = accounts[i]; Count[a] }",
    ));
    assert!(err.contains("expects expressions"), "{err}");
}

#[test]
fn a_postcondition_outside_the_loop_cannot_claim_a_final_accumulated_value() {
    let err = diagnostic(&ADD.replace(
        "    modifies",
        "    ensures { Count[admin] == 1 }\n    modifies",
    ));
    assert!(err.contains("put ensures inside"), "{err}");
}

#[test]
fn separate_rules_are_required_for_the_entry_path() {
    let err = diagnostic(&ADD.replace("requires_auth { admin }", ""));
    assert!(err.contains("separate entry and item rules"), "{err}");
}

fn generation_error(body: &str) -> String {
    compile(&contract(body), true)
        .err()
        .unwrap_or_else(|| panic!("unsound loop accepted: {body}"))
}

#[test]
fn a_shadowed_collection_cannot_replace_the_declared_input() {
    let err = generation_error(
        &ADD.replace(
            "accounts: Vec<Address>",
            "accounts: Vec<Address>, other: Vec<Address>",
        )
        .replace(
            "admin.require_auth();",
            "admin.require_auth(); let accounts = other;",
        ),
    );
    assert!(err.contains("terminal vector loop"), "{err}");
}

#[test]
fn early_return_would_leave_the_remaining_items_unchecked() {
    let err = generation_error(&ADD.replace("let who =", "if i == 1 { return; } let who ="));
    assert!(err.contains("return early"), "{err}");
}

#[test]
fn the_body_cannot_carry_a_local_accumulator_across_iterations() {
    let err = generation_error(
        &ADD.replace(
            "admin.require_auth();",
            "admin.require_auth(); let mut n: u32 = 0;",
        )
        .replace("let who =", "n += 1; let who ="),
    );
    assert!(err.contains("carry local state"), "{err}");
}

#[test]
fn an_unbounded_nested_loop_cannot_be_treated_as_one_step() {
    let err =
        generation_error(&ADD.replace("let who =", "for j in 0..accounts.len() { } let who ="));
    assert!(err.contains("nest unbounded loops"), "{err}");
}

#[test]
fn an_entry_return_cannot_bypass_the_loop() {
    let err = generation_error(&ADD.replace(
        "admin.require_auth();",
        "admin.require_auth(); if accounts.len() > 1 { return; }",
    ));
    assert!(err.contains("return early"), "{err}");
}

#[test]
fn the_iterator_item_cannot_shadow_the_rule_index() {
    let err = diagnostic(
        r#"#[contract] pub fn visit(xs:Vec<u32>)
            reads {}
            reads { for i in 0..xs.len() {} }
        { for i in xs.iter() {} }"#,
    );
    assert!(err.contains("0..items.len()"), "{err}");
}

#[test]
fn a_fixed_range_cannot_prove_all_elements_of_an_arbitrary_vector() {
    let err = diagnostic(
        r#"#[contract] pub fn visit(xs:Vec<u32>)
            reads {}
            reads { for i in 0..xs.len() {} }
        { for i in 0..3 {} }"#,
    );
    assert!(err.contains("0..items.len()"), "{err}");
}

#[test]
fn a_local_exit_cannot_hide_an_item_dependency() {
    let body = ADD
        .replace("admin.require_auth();", "admin.require_auth(); let k=1u32;")
        .replace(
            "let who =",
            "let _ = Some(i).map(|j| { if j==k { return j; } 0u32 }); let who =",
        );
    let err = generation_error(&body);
    assert!(err.contains("carry local state"), "{err}");
}

const REGISTRATION: &str = r#"
use soroban_sdk::{contract, contractimpl, contracttype, Env, Vec, BytesN};

#[contracttype]
enum Key { Signer(BytesN<32>) }

#[contract]
pub struct Registry;

#[contractimpl]
impl Registry {
    pub fn __constructor(env: Env, signers: Vec<BytesN<32>>)
        reads {}
        modifies { for i in 0..signers.len() { instance[Key::Signer(signers.get_unchecked(i))] } }
        ensures { for i in 0..signers.len() { instance[Key::Signer(signers.get_unchecked(i))].is_some() } }
    {
        for signer in signers.iter() {
            env.storage().instance().set(&Key::Signer(signer), &());
        }
    }
}
"#;

#[test]
fn sdk_iterator_proves_an_arbitrary_unit_registration_without_changing_wasm() {
    let source = contract(REGISTRATION);
    let compiled = compile(&source, true).unwrap();
    let checks = compiled.checks.unwrap();
    assert!(
        checks.rattle_source.contains("each_frame___constructor("),
        "{}",
        checks.rattle_source
    );
    verify(&compiled.wasm, &checks.contracts, None).unwrap();
    let guest = REGISTRATION
        .lines()
        .filter(|line| {
            !["reads", "modifies", "ensures"]
                .iter()
                .any(|rule| line.trim_start().starts_with(rule))
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        compiled.wasm,
        compile_unverified(&contract(&guest)).unwrap().wasm
    );
}

#[test]
fn writing_an_extra_signer_violates_the_arbitrary_item_frame() {
    let err = proof_error(&REGISTRATION.replace(
        "env.storage().instance().set(",
        "env.storage().instance().set(&Key::Signer(signers.get_unchecked(0)), &());
         env.storage().instance().set(",
    ));
    assert!(
        err.contains("Iteration") && err.contains("modifies"),
        "{err}"
    );
}

fn each_account() -> String {
    ADD.replace(
        "for i in 0..accounts.len() {\n        let who = accounts.get_unchecked(i);",
        "for who in accounts.iter() {",
    )
}

#[test]
fn the_entry_and_step_are_independent_even_with_scratch_locals_and_repeated_keys() {
    let body = each_account()
        .replace(
            "admin.require_auth();",
            "let owner = admin.clone(); owner.require_auth();",
        )
        .replace(
            "Count.set(who, Count.get_or(who,0) + 1);",
            "let before = Count.get_or(who,0); Count.set(who, before + 1);",
        );
    let proof = model(&body);
    assert!(
        proof.contains("frame_add") && proof.contains("each_claim_add_0"),
        "{proof}"
    );
    let err = proof_error(&body.replace("owner.require_auth();", ""));
    assert!(err.contains("requires_auth"), "{err}");
    for invalid in [
        body.replace("before + 1", "before + 2"),
        body.replace("old(Count[accounts[i]]) + 1", "1"),
    ] {
        let err = proof_error(&invalid);
        assert!(
            err.contains("ensures") && err.contains("Iteration"),
            "{err}"
        );
    }
}

#[test]
fn the_item_must_come_from_an_unmodified_vector_argument() {
    let body = REGISTRATION.replace("signers: Vec<BytesN<32>>", "mut signers: Vec<BytesN<32>>");
    for invalid in [
        body.replace("for signer in", "signers.pop_back(); for signer in"),
        body.replace(
            "for signer in",
            "let xs = &mut signers; xs.pop_back(); for signer in",
        ),
        body.replace(
            "env.storage()",
            "signers.push_back(signer.clone()); env.storage()",
        ),
        body.replace("env.storage()", "signers = signers.clone(); env.storage()"),
    ] {
        let err = generation_error(&invalid);
        assert!(err.contains("reassign inputs"), "{err}");
    }
    let shadowed = each_account()
        .replace(
            "accounts: Vec<Address>",
            "accounts: Vec<Address>, other: Vec<Address>",
        )
        .replace(
            "admin.require_auth();",
            "admin.require_auth(); let accounts = other;",
        );
    let err = generation_error(&shadowed);
    assert!(err.contains("terminal vector loop"), "{err}");
}

#[test]
fn the_iterator_body_cannot_skip_a_step_or_carry_a_local() {
    for statement in [
        "if who == admin { return; }",
        "for _other in accounts.iter() {}",
        "n += 1;",
        "let _ = n;",
    ] {
        let body = each_account()
            .replace(
                "admin.require_auth();",
                "admin.require_auth(); let mut n = 0u32;",
            )
            .replace("Count.set(", &format!("{statement} Count.set("));
        let err = generation_error(&body);
        assert!(err.contains("carry local state"), "{statement}: {err}");
    }
}

#[test]
fn the_iterator_and_all_indexed_rules_must_describe_the_same_full_range() {
    for header in [
        "for who in accounts.iter().rev()",
        "for who in accounts.into_iter()",
        "for who in accounts.clone().iter()",
        "for who in accounts.iter::<u32>()",
        "for who in accounts.iter(1)",
        "for who in others.iter()",
        "for mut who in accounts.iter()",
        "for ref who in accounts.iter()",
        "for _ in accounts.iter()",
        "'batch: for who in accounts.iter()",
    ] {
        let err = diagnostic(&each_account().replace("for who in accounts.iter()", header));
        assert!(err.contains("items.iter()"), "{header}: {err}");
    }
    let err = diagnostic(&each_account().replacen("for i in", "for j in", 1));
    assert!(err.contains("same range"), "{err}");
    let err = diagnostic(&each_account().replace("0..accounts", "1..accounts"));
    assert!(err.contains("0..items.len()"), "{err}");
}
