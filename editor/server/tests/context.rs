//! IntelliSense in incomplete source, SDK expressions and Rattle-only contexts.
mod support;
use support::*;

#[test]
fn storage_selector_explains_the_available_lifetime_choices() {
    let choices = complete("fn f(env: Env) { env.storage().| }");
    let persistent = choices
        .iter()
        .find(|it| it["label"] == "persistent")
        .unwrap();
    assert!(persistent["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("restored"));
    let temp = choices
        .iter()
        .find(|it| it["label"] == "temporary")
        .unwrap();
    assert_eq!(temp["insertText"], "temporary()");
}

#[test]
fn references_to_address_fields_offer_authorization() {
    let values = complete("struct User { owner: Address } fn f(user: User) { user.owner.| }");
    assert!(labels(&values).contains(&"require_auth"));
}

#[test]
fn clones_preserve_their_receiver_type() {
    let values = complete("fn f(user: &Address) { user.clone().| }");
    assert!(labels(&values).contains(&"require_auth"));
}

#[test]
fn constructing_a_typed_map_preserves_nested_element_types() {
    let values=complete("fn f(env:Env) { let m=Map::<u32, Vec<Address>>::new(&env); m.get(1).unwrap().first().unwrap().| }");
    assert!(labels(&values).contains(&"require_auth"), "{values:?}");
}

#[test]
fn a_helper_return_type_propagates_to_members() {
    let values = complete("fn one() -> Address { todo!() } fn f() { one().| }");
    assert!(labels(&values).contains(&"require_auth"));
}

#[test]
fn self_associated_methods_propagate_their_return_types() {
    let values = complete(
        "struct C; impl C { fn owner() -> Address { todo!() } fn f() { Self::owner().| } }",
    );
    assert!(labels(&values).contains(&"require_auth"));
}

#[test]
fn client_constructors_are_suggested_from_contractclient_traits() {
    let values = complete(
        "#[contractclient] trait Registry { fn check(a:Address); } fn f(){ Registry::ne| }",
    );
    assert_eq!(labels(&values), vec!["new"]);
}

#[test]
fn a_struct_event_literal_can_publish() {
    let values =
        complete("#[contractevent] struct Fee { value:i128 } fn f(){ Fee { value: 4 }.| }");
    assert!(labels(&values).contains(&"publish"));
}

#[test]
fn some_has_option_methods_instead_of_the_inner_types_methods() {
    let values = complete("fn f(a: Address) { Some(a).| }");
    let names = labels(&values);
    assert!(names.contains(&"unwrap_or") && names.contains(&"is_some"));
    assert!(!names.contains(&"require_auth"));
}

#[test]
fn checked_arithmetic_is_suggested_for_suffixed_integer_literals() {
    let values = complete("fn f(){ let n = 1u32; n.| }");
    assert!(labels(&values).contains(&"checked_add"));
}

#[test]
fn primitive_bounds_are_associated_constants() {
    let values = complete("fn f(){ u32::| }");
    assert_eq!(labels(&values), ["BITS", "MAX", "MIN", "default"]);
}

#[test]
fn old_receives_an_optional_storage_entry() {
    let values = complete("fn f() ensures { old(instance[COUNT]).| } {}");
    assert!(labels(&values).contains(&"unwrap_or_default"));
}

#[test]
fn result_members_follow_the_declared_return_type() {
    let values = complete("fn f()->Option<Address> ensures { result.| } {}");
    assert!(labels(&values).contains(&"is_some"));
}

#[test]
fn require_auth_prioritizes_addresses_and_storage() {
    let values = complete("fn f(env: Env, owner: Address, amount: i128)\n requires_auth { | }\n{}");
    let names = labels(&values);
    assert!(names.contains(&"owner") && names.contains(&"instance"));
    assert!(!names.contains(&"amount") && !names.contains(&"env"));
}

#[test]
fn sdk_attributes_match_the_soroban_parser() {
    let values = complete("#[|]");
    let names = labels(&values);
    assert!(names.contains(&"contractinterface") && names.contains(&"contractimpl"));
    assert!(names.contains(&"contracttrait") && names.contains(&"contractargs"));
    assert!(!names.contains(&"crate_name"));
}

#[test]
fn inner_attributes_include_the_dialect() {
    let values = complete("#![|]");
    assert_eq!(
        labels(&values),
        ["crate_name", "dialect(Rust)", "no_std", "soroban"]
    );
}

#[test]
fn type_positions_offer_user_types_and_client_names() {
    let values = complete(
        "type Amount = i128; #[contractclient(name = \"PaymentClient\")] trait Token {} struct Asset; fn f(x: |) {}",
    );
    let names = labels(&values);
    assert!(
        names.contains(&"Amount") && names.contains(&"PaymentClient") && names.contains(&"Asset")
    );
    assert!(!names.contains(&"fn"));
}

#[test]
fn partial_rule_does_not_add_a_second_set_of_braces() {
    let values = complete("fn f()->u32\n ens| { result == 1 }\n{1}");
    let candidate = values.iter().find(|v| v["label"] == "ensures").unwrap();
    assert!(candidate.get("insertText").is_none());
}

#[test]
fn suggestions_do_not_duplicate_existing_parentheses() {
    let values = complete("fn f(env:Env){ env.stora|ge() }");
    assert_eq!(labels(&values), ["storage"]);
    assert!(values[0].get("insertText").is_none());
}

#[test]
fn unclosed_string_stays_quiet_at_the_end_of_the_document() {
    assert!(complete("fn f() { \"unfinished|").is_empty());
}

#[test]
fn incomplete_type_parameters_do_not_trigger_unqualified_suggestions() {
    assert!(complete("fn f() { x.get<A>().| }").is_empty());
}

#[test]
fn closing_angle_without_an_opening_angle_is_recoverable() {
    assert!(complete("fn f() { x >().| }").is_empty());
}

#[test]
fn a_loop_variable_is_in_scope_inside_the_loop() {
    let values = complete("fn f() { for n in 0..10 { | } }");
    assert!(labels(&values).contains(&"n"));
}

#[test]
fn a_loop_variable_expires_at_the_closing_brace() {
    let values = complete("fn f() { for n in 0..10 {} | }");
    assert!(!labels(&values).contains(&"n"));
}

#[test]
fn signature_help_ignores_function_declarations() {
    assert!(cursor(&mut ready(), "fn f(|) {}", "textDocument/signatureHelp").is_null());
}

#[test]
fn signature_help_respects_a_quoted_comma() {
    assert!(cursor(
        &mut ready(),
        "fn f(s:String){} fn g(){f(\"abc,|\")}",
        "textDocument/signatureHelp"
    )
    .is_null());
}

#[test]
fn signature_help_in_an_array_belongs_to_the_enclosing_call() {
    let sig = cursor(
        &mut ready(),
        "fn f(xs:Bytes){} fn g(){ f([1, |]) }",
        "textDocument/signatureHelp",
    );
    assert_eq!(sig["activeParameter"], 0);
    assert_eq!(sig["signatures"][0]["parameters"][0]["label"], "xs:Bytes");
}

#[test]
fn signature_help_does_not_leak_across_a_block_boundary() {
    assert!(cursor(&mut ready(), "fn f(){ | }", "textDocument/signatureHelp").is_null());
}

#[test]
fn signature_help_on_a_variable_is_empty() {
    assert!(cursor(
        &mut ready(),
        "fn f(x:u32){ x(|) }",
        "textDocument/signatureHelp"
    )
    .is_null());
}

#[test]
fn event_signature_help_lists_the_declared_fields() {
    let sig=cursor(&mut ready(),"#[contractevent] struct Paid { #[topic] who: Address, value: i128 } fn f() emits { Paid(who, |) } {}","textDocument/signatureHelp");
    assert_eq!(
        sig["signatures"][0]["label"],
        "Paid(who: Address, value: i128)"
    );
}

#[test]
fn client_signature_help_omits_the_implicit_environment() {
    let sig=cursor(&mut ready(),"#[contractclient] trait Policy { fn check(env:Env, owner:Address); } fn f(c:Policy){ c.check(|) }","textDocument/signatureHelp");
    assert_eq!(sig["signatures"][0]["label"], "fn check(owner: &Address)");
}

#[test]
fn a_completed_local_is_visible_at_the_last_insertion_point() {
    let values = complete("fn f() { let answer: u32 = 1; | }");
    assert!(labels(&values).contains(&"answer"));
}

#[test]
fn parameters_stay_out_of_file_scope_after_a_complete_method() {
    let values = complete("fn f(account: Address) { }\n|");
    assert!(!labels(&values).contains(&"account"));
}

#[test]
fn the_next_lines_body_is_never_reused_as_a_new_clause() {
    let values = complete("fn f() -> u32\n    en|\n{ 1 }");
    let ensures = values.iter().find(|v| v["label"] == "ensures").unwrap();
    assert_eq!(ensures["insertText"], "ensures { $0 }");
}

#[test]
fn an_existing_storage_bracket_is_reused() {
    let values = complete("fn f()\n  reads { ins|[KEY] }\n{}");
    assert!(values[0].get("insertText").is_none());
}

#[test]
fn impl_scope_exposes_self_and_document_types_but_hides_bare_methods() {
    let items=complete("#[contractevent] struct Sent { value:u32 } enum Key { Total } trait Check {} struct Payment; impl Payment { fn helper(){} fn call(){ | } }");
    let names = labels(&items);
    assert!(names.contains(&"Sent") && names.contains(&"Key") && names.contains(&"Check"));
    assert!(names.contains(&"Self") && !names.contains(&"helper"));
}

#[test]
fn symbol_candidates_match_the_text_already_typed() {
    let items = complete("fn f(amount: u32, owner: Address) { ow| }");
    assert_eq!(labels(&items), vec!["owner"]);
}

#[test]
fn unreasonably_long_inferred_types_are_not_expanded_into_new_queries() {
    let text = format!(
        "fn f(items:Vec<{}>) {{ items.first().| }}",
        "T".repeat(1200)
    );
    assert!(complete(&text).is_empty());
}

#[test]
fn a_tuple_return_type_and_an_existing_rule_allow_another_clause() {
    let values = complete("fn pair() -> (u32, Address)\n    reads {}\n    |\n{}");
    assert!(labels(&values).contains(&"ensures"));
}

#[test]
fn an_inferred_storage_local_displays_its_type_in_the_list() {
    let values = complete("fn f(env:Env) { let entries = env.storage().instance(); ent| }");
    assert_eq!(values[0]["detail"], "let entries: Instance");
}

#[test]
fn completion_keeps_the_number_of_candidates_bounded() {
    let mut text = String::new();
    for i in 0..600 {
        text.push_str(&format!("const KEY_{i}: u32 = {i};\n"));
    }
    text.push_str("fn get() { KEY_| }");
    let values = complete(&text);
    assert_eq!(values.len(), 512);
}
