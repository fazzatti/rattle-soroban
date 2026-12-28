use super::select;
use rattle_soroban::compile_unverified;

const SOURCE: &str = include_str!("../../../examples/hello-world/hello.rt");

#[test]
fn executable_edits_cannot_be_accepted_as_a_proof_rule() {
    let original = compile_unverified(SOURCE).unwrap().wasm;
    let changed = SOURCE.replace("Hello", "Hi");
    let err = select(
        SOURCE.to_owned(),
        changed,
        &original,
        vec!["hello".into()],
        vec![],
    )
    .unwrap_err();
    assert!(err.to_string().contains("changed the generated Wasm"));
}

#[test]
fn an_invalid_proposal_returns_the_original_program_with_a_review_request() {
    let original = compile_unverified(SOURCE).unwrap().wasm;
    let (text, pending) = select(
        SOURCE.to_owned(),
        "invalid proof".into(),
        &original,
        vec!["hello".into()],
        vec![],
    )
    .unwrap();
    assert!(text.contains("TODO"));
    assert_eq!(pending, ["hello"]);
    assert_eq!(compile_unverified(&text).unwrap().wasm, original);
}

// The recognizer is intentionally conservative even for ASTs a particular
// compiler version does not yet lower.
fn suggested(body: &str) -> Option<Vec<String>> {
    let f: syn::ImplItemFn =
        syn::parse_str(&format!("pub fn f(env:Env) -> u32 {{ {body} }}")).unwrap();
    super::rules::suggest(&f.block)
}

#[test]
fn character_literals_are_not_inferred_as_integer_rules() {
    assert!(suggested("'1'").is_none());
}

#[test]
fn an_unbound_storage_handle_must_be_reviewed() {
    assert!(suggested("store.get(&KEY).unwrap_or(0)").is_none());
}

#[test]
fn a_local_option_cannot_implicitly_become_a_storage_read() {
    assert!(suggested("amount.unwrap_or(0)").is_none());
}

#[test]
fn a_vector_lookup_cannot_implicitly_become_a_storage_read() {
    assert!(suggested("v.get(1).unwrap_or(0)").is_none());
}

#[test]
fn chained_lookups_are_not_rewritten_as_direct_storage_reads() {
    assert!(suggested("v.first().unwrap_or(0)").is_none());
}

#[test]
fn a_fallible_result_requires_a_handwritten_rule() {
    assert!(suggested("env.storage().instance().get(&COUNT).unwrap()").is_none());
}

#[test]
fn unrelated_macros_are_left_for_review() {
    assert!(suggested("custom!(&env, 1)").is_none());
}

#[test]
fn an_early_return_requires_a_handwritten_rule() {
    assert!(suggested("return 7;").is_none());
}

#[test]
fn writing_a_constant_does_not_imply_an_increment() {
    assert!(suggested("let n=env.storage().instance().get(&COUNT).unwrap_or(0); let m=1; env.storage().instance().set(&COUNT,&m); m").is_none());
}

#[test]
fn subtracting_a_balance_cannot_be_interpreted_as_a_deposit() {
    assert!(suggested("let n=env.storage().instance().get(&COUNT).unwrap_or(0); let m=n-1; env.storage().instance().set(&COUNT,&m); m").is_none());
}

#[test]
fn a_second_side_effect_is_not_ignored() {
    assert!(suggested("let n=env.storage().instance().get(&COUNT).unwrap_or(0); a.require_auth(); env.storage().instance().set(&COUNT,&n); n").is_none());
}

#[test]
fn a_helper_call_cannot_be_interpreted_as_a_direct_store() {
    assert!(suggested(
        "let mut n=env.storage().instance().get(&COUNT).unwrap_or(0); n+=1; save(&COUNT,&n); n"
    )
    .is_none());
}

#[test]
fn doubling_the_previous_value_needs_an_explicit_old_value_expression() {
    assert!(suggested("let mut n=env.storage().instance().get(&COUNT).unwrap_or(0); n+=n; env.storage().instance().set(&COUNT,&n); n").is_none());
}

#[test]
fn a_matching_name_in_another_domain_is_not_an_in_place_update() {
    assert!(suggested("let mut n=env.storage().instance().get(&COUNT).unwrap_or(0); n+=1; env.storage().persistent().set(&COUNT,&n); n").is_none());
}

#[test]
fn a_plain_method_call_does_not_create_a_storage_handle() {
    assert!(suggested("let n = v.clone(); n").is_none());
}

#[test]
fn an_increment_preserves_a_temporary_key_and_a_caller_supplied_delta() {
    let clauses = suggested("let t=env.storage().temporary(); let n:u32=t.get(&K).unwrap_or(2); let total=n+by; t.set(&K,&total); total").unwrap();
    assert_eq!(
        clauses,
        [
            "reads { temporary[K] }",
            "modifies { temporary[K] }",
            "ensures { result == old(temporary[K]).unwrap_or(2) + by }",
            "ensures { temporary[K] == Some(result) }",
        ]
    );
}

#[test]
fn a_public_getter_keeps_its_persistent_lookup_and_fallback() {
    let clauses = suggested("env.storage().persistent().get(&account).unwrap_or(7)").unwrap();
    assert_eq!(
        clauses,
        [
            "reads { persistent[account] }",
            "ensures { result == old(persistent[account]).unwrap_or(7) }"
        ]
    );
}

#[test]
fn a_vector_of_text_keeps_its_length_and_each_input_in_order() {
    let clauses = suggested(r#"vec![&env, String::from_str(&env,"Hi"), name]"#).unwrap();
    assert_eq!(
        clauses,
        [
            "reads {}",
            "ensures { result.len() == 2 }",
            r#"ensures { result.get_unchecked(0) == "Hi" }"#,
            "ensures { result.get_unchecked(1) == name }"
        ]
    );
}

#[test]
fn a_literal_boolean_can_be_an_exact_result() {
    assert_eq!(
        suggested("true").unwrap(),
        ["reads {}", "ensures { result == true }"]
    );
}

#[test]
fn only_default_method_bodies_can_receive_generated_clauses() {
    let t: syn::ItemTrait = syn::parse_quote! {
        trait Samples {
            type Item;
            const N:u32;
            fn f();
            fn g()->u32{7}
        }
    };
    assert_eq!(
        super::defaults(&t)
            .map(|(id, _)| id.to_string())
            .collect::<Vec<_>>(),
        ["g"]
    );
}
