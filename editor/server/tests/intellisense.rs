mod support;
use serde_json::json;
use support::*;

#[test]
fn method_chain_only_offers_operations_on_this_storage_class() {
    let items = complete("fn f(env: Env) { env.storage().instance().| }");
    let names = labels(&items);
    assert!(names.contains(&"get") && names.contains(&"set") && names.contains(&"extend_ttl"));
    assert!(!names.contains(&"persistent") && !names.contains(&"require_auth"));
    let set = items.iter().find(|i| i["label"] == "set").unwrap();
    assert!(set["detail"].as_str().unwrap().contains("key: &K"));
    assert_eq!(set["kind"], 2);
}

#[test]
fn an_inferred_local_keeps_its_type_during_a_partial_edit() {
    let items =
        complete("fn f(env: Env) { let persistent = env.storage().persistent(); persistent.ge|");
    assert!(labels(&items).contains(&"get"));
    assert!(!labels(&items).contains(&"set"));
}

#[test]
fn explicit_storage_type_arguments_flow_through_unwrap() {
    let items = complete(
        "fn f(env: Env) { env.storage().instance().get::<_, Address>(&OWNER).unwrap().| }",
    );
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn collection_element_types_flow_through_options() {
    let items = complete("fn f(owners: Vec<Address>) { owners.get(0).unwrap().| }");
    assert!(labels(&items).contains(&"require_auth_for_args"));
}

#[test]
fn only_associated_methods_appear_after_a_double_colon() {
    let items = complete("fn f(env: Env) { String::| }");
    let names = labels(&items);
    assert!(names.contains(&"from_str"));
    assert!(!names.contains(&"len"));
}

#[test]
fn keys_and_data_key_variants_have_their_own_context() {
    let items=complete("const COUNT: Symbol = symbol_short!(\"count\");\nconst OWNER: Symbol = symbol_short!(\"owner\");\nfn f(env: Env)\n reads { instance[|] }\n{}");
    let names = labels(&items);
    assert!(names.contains(&"COUNT") && names.contains(&"OWNER"));
    assert!(!names.contains(&"modifies") && !names.contains(&"Env"));
}

#[test]
fn completion_of_a_data_key_lists_just_its_variants() {
    let items=complete("#[contracttype] enum DataKey { Owner, Balance(Address) }\nfn f()\n  reads { persistent[DataKey::|] }\n{}");
    assert_eq!(labels(&items), vec!["Balance", "Owner"]);
}

#[test]
fn event_names_are_offered_in_an_emits_clause() {
    let items = complete(
        "#[contractevent] struct Paid { amount: i128 }\nstruct Other;\nfn f() emits { | } {}",
    );
    assert_eq!(labels(&items), vec!["Paid"]);
    assert!(items[0]["detail"]
        .as_str()
        .unwrap()
        .contains("amount: i128"));
}

#[test]
fn completions_on_an_empty_line_before_the_body_are_verification_clauses() {
    let items = complete("fn f(env: Env)\n   |\n{}");
    let names = labels(&items);
    assert!(names.contains(&"modifies") && names.contains(&"reads") && names.contains(&"ensures"));
    assert!(!names.contains(&"let"));
}

#[test]
fn suggestions_inside_postconditions_include_old_and_result() {
    let items = complete("fn f(amount:i128)->i128 ensures { | } { amount }");
    let names = labels(&items);
    assert!(names.contains(&"old") && names.contains(&"result") && names.contains(&"amount"));
    assert!(!names.contains(&"modifies"));
}

#[test]
fn method_body_does_not_offer_postcondition_only_names() {
    let items = complete("fn f(user: Address) { | }");
    let names = labels(&items);
    assert!(names.contains(&"user"));
    assert!(!names.contains(&"result") && !names.contains(&"old") && !names.contains(&"ensures"));
}

#[test]
fn fields_are_specific_to_the_receiver() {
    let items=complete("struct Position { owner: Address, shares: i128 } struct Other { balance: u32 } fn f(p: Position) { p.| }");
    let names = labels(&items);
    assert!(names.contains(&"shares") && names.contains(&"owner"));
    assert!(!names.contains(&"balance"));
}

#[test]
fn contract_client_completions_come_from_its_trait() {
    let items=complete("#[contractclient(name = \"PolicyClient\")] pub trait Rule { fn approve(env:Env, who:Address) -> bool; }\nfn f(env:Env,id:Address) { let c = PolicyClient::new(&env, &id); c.| }");
    assert!(labels(&items).contains(&"approve"));
}

#[test]
fn a_line_comment_is_not_a_completion_site() {
    assert!(complete("fn f(env: Env) { // env.|\n}").is_empty());
}

#[test]
fn a_raw_string_is_not_a_completion_site() {
    assert!(complete("fn f() { r#\"env.|\"# }").is_empty());
}

#[test]
fn sdk_signature_help_counts_only_direct_arguments() {
    let result = cursor(
        &mut ready(),
        "fn f(env: Env) { env.storage().instance().set(&DataKey::Transfer(a, b), |) }",
        "textDocument/signatureHelp",
    );
    assert_eq!(result["activeParameter"], 1);
    assert_eq!(result["signatures"][0]["parameters"][1]["label"], "val: &V");
}

#[test]
fn helper_signature_help_recognizes_nested_type_arguments() {
    let result = cursor(
        &mut ready(),
        "fn helper(items: Map<Address, i128>, user: Address) {} fn f(){ helper(items, |) }",
        "textDocument/signatureHelp",
    );
    assert_eq!(result["activeParameter"], 1);
    assert_eq!(
        result["signatures"][0]["parameters"][0]["label"],
        "items: Map<Address, i128>"
    );
}

#[test]
fn sdk_hover_describes_the_method_on_this_receiver() {
    let result = cursor(
        &mut ready(),
        "fn f(env: Env){env.storage().instance().g|et(&KEY)}",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(
        text.contains("Instance") && text.contains("Option<V>"),
        "{text}"
    );
}

#[test]
fn supported_sdk_signatures_track_the_compiler_parity_inventory() {
    use std::collections::BTreeSet;
    let inventory = include_str!("../../../compiler/tests/parity/catalog.txt")
        .lines()
        .chain(include_str!("../../../compiler/tests/parity/generated.txt").lines())
        .map(|l| l.split_once('\t').unwrap().0)
        .collect::<BTreeSet<_>>();
    let sdk: serde_json::Value = serde_json::from_str(include_str!("../src/sdk.json")).unwrap();
    let mut signatures = BTreeSet::new();
    for (owner, ty) in sdk["types"].as_object().unwrap() {
        for (method, item) in ty["methods"].as_object().unwrap() {
            let signature = item["signature"].as_str().unwrap();
            assert!(
                signature.starts_with("pub ") && signature.contains(&format!("fn {method}")),
                "{owner}.{method}: {signature}"
            );
            assert!(!signature.contains("<a ") && !signature.contains("&lt;"));
            signatures.insert(format!("{owner}.{method}"));
        }
    }
    assert_eq!(inventory, signatures.iter().map(String::as_str).collect());
}

#[test]
fn missing_or_invalid_positions_return_null() {
    let mut s = ready();
    open(&mut s, "// 🔬");
    let bad = request(
        &mut s,
        "textDocument/hover",
        json!({"textDocument":{"uri":URI},"position":{"line":0,"character":4}}),
    );
    assert!(bad.is_null());
}
