//! Exercise the public LSP at the same cursor positions as a contract author.
mod support;
use support::*;

#[test]
fn env_parameter_hover_keeps_the_binding_and_explains_the_rust_type() {
    let result = cursor(&mut ready(), "fn f(e|nv: Env) {}", "textDocument/hover");
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("env: Env"));
    assert!(text.contains("soroban_sdk::Env"));
    assert!(text.contains("pub struct Env"));
    assert!(text.contains("provides access to the environment"));
}

#[test]
fn imported_env_has_a_versioned_link_to_the_sdk_reference() {
    let result = cursor(
        &mut ready(),
        "use soroban_sdk::{Address, E|nv};",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("```rust\npub struct Env"));
    assert!(text.contains("https://docs.rs/soroban-sdk/30.1.0/soroban_sdk/struct.Env.html"));
}

#[test]
fn type_annotation_has_sdk_docs_even_on_a_qualified_path() {
    let result = cursor(
        &mut ready(),
        "fn f(ctx: &soroban_sdk::E|nv) {}",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("soroban_sdk::Env"));
    assert!(text.contains("currently executing contract"));
}

#[test]
fn env_hover_follows_the_type_regardless_of_the_binding_name() {
    let result = cursor(
        &mut ready(),
        "fn f(context: &Env) { con|text.ledger() }",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("soroban_sdk::Env"));
    assert!(text.contains("provides access to the environment"));
}

#[test]
fn docs_follow_the_inferred_return_type_into_a_local() {
    let result = cursor(
        &mut ready(),
        "fn f(ctx: Env) { let block = ctx.ledger(); blo|ck.sequence() }",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("let block: Ledger"));
    assert!(text.contains("soroban_sdk::ledger::Ledger"));
    assert!(text.contains("retrieves information about the current ledger"));
}

#[test]
fn member_hover_includes_the_rust_signature_and_explanation() {
    let result = cursor(
        &mut ready(),
        "fn f(env: Env) { env.ledger().se|quence() }",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("soroban_sdk::ledger::Ledger"));
    assert!(text.contains("pub fn sequence(&self) -> u32"));
    assert!(text.contains("Returns the sequence number"));
    assert!(text.contains("struct.Ledger.html#method.sequence"));
}

#[test]
fn supported_environment_members_all_offer_documentation_and_an_inline_signature() {
    let items = complete("fn f(env: Env) { env.| }");
    let sdk: Vec<_> = items
        .iter()
        .filter(|item| item["label"] != "clone")
        .collect();
    assert_eq!(sdk.len(), 14);
    assert!(sdk.iter().any(|item| item["label"] == "crypto_hazmat"
        && item["labelDetails"]["description"] == "CryptoHazmat"));
    assert!(sdk.into_iter().all(|item| item["documentation"]["value"]
        .as_str()
        .is_some_and(|text| text.contains("#method."))));
    assert!(items
        .iter()
        .all(|item| item["labelDetails"]["detail"].is_string()));
    assert!(!labels(&items).contains(&"mock_all_auths"));
}

#[test]
fn storage_suggestion_displays_its_return_type_without_changing_the_insertion() {
    let items = complete("fn f(env: Env) { env.sto| }");
    let storage = &items[0];
    assert_eq!(storage["label"], "storage");
    assert_eq!(storage["labelDetails"]["detail"], "()");
    assert_eq!(storage["labelDetails"]["description"], "Storage");
    assert_eq!(storage["insertText"], "storage()");
    assert!(storage["detail"]
        .as_str()
        .unwrap()
        .contains("fn storage(&self) -> Storage"));
    assert_eq!(storage["documentation"]["kind"], "markdown");
    assert!(storage["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("accessing and updating persistent data"));
}

#[test]
fn env_type_completion_uses_the_rust_declaration() {
    let items = complete("fn f(ctx: En|) {}");
    let item = items.iter().find(|it| it["label"] == "Env").unwrap();
    assert_eq!(item["detail"], "pub struct Env");
    assert!(item["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("soroban_sdk::Env"));
}

#[test]
fn the_bound_value_has_documentation_in_the_completion_list() {
    let items = complete("fn f(context: &Env) { cont| }");
    let item = items.iter().find(|it| it["label"] == "context").unwrap();
    assert!(item["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("soroban_sdk::Env"));
}

#[test]
fn signature_help_includes_the_rust_panic_conditions_and_type_bounds() {
    let result = cursor(
        &mut ready(),
        "fn f(env: Env) { env.invoke_contract(&addr, |) }",
        "textDocument/signatureHelp",
    );
    assert_eq!(result["activeParameter"], 1);
    let sig = &result["signatures"][0];
    assert!(sig["label"]
        .as_str()
        .unwrap()
        .contains("contract_address: &Address"));
    let text = sig["documentation"]["value"].as_str().unwrap();
    assert!(text.contains("TryFromVal<Env, Val>"));
    assert!(text.contains("Panics"));
    assert!(text.contains("does not match a registered contract"));
}

#[test]
fn a_local_type_with_the_same_name_does_not_inherit_the_sdk_methods() {
    let items = complete("struct Env { height: u32 } fn f(env: Env) { env.| }");
    assert_eq!(labels(&items), ["height"]);
}

#[test]
fn a_local_type_with_the_same_name_does_not_inherit_the_sdk_docs() {
    let result = cursor(
        &mut ready(),
        "struct Env { height: u32 } fn f(e|nv: Env) {}",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("env: Env"));
    assert!(!text.contains("soroban_sdk"));
}

#[test]
fn unrelated_paths_do_not_turn_into_sdk_type_hovers() {
    let result = cursor(
        &mut ready(),
        "fn f(ctx: other::E|nv) {}",
        "textDocument/hover",
    );
    assert!(result.is_null());
}

#[test]
fn hovering_a_builtin_option_operation_does_not_claim_it_belongs_to_the_sdk() {
    let result = cursor(
        &mut ready(),
        "fn f(value: Option<u32>) { value.unw|rap() }",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("fn unwrap(self) -> u32"));
    assert!(text.contains("trap on None"));
    assert!(!text.contains("soroban_sdk"));
}

#[test]
fn builtin_signature_help_keeps_the_default_argument() {
    let result = cursor(
        &mut ready(),
        "fn f(value: Option<u32>) { value.unwrap_or(|) }",
        "textDocument/signatureHelp",
    );
    let entry = &result["signatures"][0];
    assert_eq!(entry["parameters"][0]["label"], "default: T");
    assert!(entry["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("supplied default"));
}

#[test]
fn a_missing_member_does_not_pick_up_an_unrelated_sdk_type() {
    let result = cursor(
        &mut ready(),
        "fn f(env: Env) { env.Add|ress }",
        "textDocument/hover",
    );
    assert!(result.is_null());
}

#[test]
fn a_return_type_without_a_rustdoc_page_does_not_emit_a_broken_link() {
    let result = cursor(
        &mut ready(),
        "fn f(data: Bytes) { data.to_buffer::<32>().as_sl|ice() }",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("pub fn as_slice(&self) -> &[u8]"));
    assert!(!text.contains("docs.rs"));
}

#[test]
fn fully_qualified_sdk_types_work_beside_a_local_type_of_the_same_name() {
    let result = cursor(
        &mut ready(),
        "struct Env { height: u32 } fn f(env: soroban_sdk::Env) { env.sto|rage() }",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("pub fn storage(&self) -> Storage"));
}

#[test]
fn module_qualified_static_constructors_have_sdk_docs() {
    let items = complete("fn f(env: Env) { token::Client::ne| }");
    let new = items.iter().find(|it| it["label"] == "new").unwrap();
    assert!(new["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("soroban_sdk::token::TokenClient"));
    assert_eq!(new["insertText"], "new($0)");
}

#[test]
fn a_rattle_enum_takes_precedence_over_the_sdk_type_in_annotations() {
    let items = complete("enum Env { Production, Local } fn f(env: En|) {}");
    let env = items.iter().find(|it| it["label"] == "Env").unwrap();
    assert!(!env["detail"].as_str().unwrap().contains("pub struct Env"));
    assert!(env.get("documentation").is_none());
}

#[test]
fn a_value_in_the_term_namespace_does_not_hide_the_rust_type() {
    let items = complete("fn f(context: Env) { let Env = 5u32; context.led| }");
    assert_eq!(labels(&items), ["ledger"]);
    assert_eq!(items[0]["labelDetails"]["description"], "Ledger");
}

#[test]
fn shadowed_parameters_cannot_add_sdk_docs_to_an_inner_number() {
    let items = complete("fn f(env: Env) { let env = 5u32; en| }");
    let item = items.iter().find(|it| it["label"] == "env").unwrap();
    assert_eq!(item["detail"], "let env: u32");
    let docs = item["documentation"]["value"].as_str().unwrap();
    assert!(docs.contains("primitive.u32"));
    assert!(!docs.contains("soroban_sdk"));
}

#[test]
fn return_types_on_borrowed_soroban_collections_resolve_self_to_the_collection() {
    let items = complete("fn f(values: &Vec<u32>) { values.sli| }");
    let item = items.iter().find(|it| it["label"] == "slice").unwrap();
    assert_eq!(item["labelDetails"]["description"], "Vec<u32>");
}

#[test]
fn a_type_from_another_module_does_not_expose_env_methods() {
    let items = complete("fn f(external: other::Env) { external.| }");
    assert!(items.is_empty());
}
