//! Recovery between keystrokes must not invent bindings or SDK methods.
mod support;
use support::*;

#[test]
fn unknown_import_modules_do_not_leak_globals() {
    assert!(complete("use soroban_sdk::unknown::|;").is_empty());
}

#[test]
fn an_empty_file_has_language_completions() {
    assert!(labels(&complete("|")).contains(&"fn"));
}

#[test]
fn a_shadowed_type_does_not_hide_explicit_sdk_imports() {
    let items = complete("struct Address; use soroban_sdk::Add|;");
    assert_eq!(labels(&items), ["Address"]);
    assert!(items[0]["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("soroban_sdk::Address"));
}

#[test]
fn an_unfinished_derive_does_not_invent_a_trait() {
    let hover = cursor(
        &mut ready(),
        "#[derive(Clon|ed)] struct A;",
        "textDocument/hover",
    );
    assert!(hover.is_null());
}

#[test]
fn a_response_uses_general_help_until_its_index_is_known() {
    let hover = cursor(
        &mut ready(),
        "fn f() ensures { res|ponse() == result } { 0 }",
        "textDocument/hover",
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("response(index)"));
}

#[test]
fn a_half_typed_integer_constant_has_no_hover() {
    assert!(cursor(&mut ready(), "fn f(){ u32::MA| }", "textDocument/hover").is_null());
}

#[test]
fn a_wide_integer_cannot_resolve_an_unknown_constant() {
    assert!(cursor(&mut ready(), "fn f(){ U256::NOP|E }", "textDocument/hover").is_null());
}

#[test]
fn an_unrecognized_macro_does_not_fabricate_a_collection() {
    assert!(complete("fn f() { other![1u32].| }").is_empty());
}

#[test]
fn an_invalid_index_has_no_inferred_type() {
    assert!(complete("fn f(a:Address){ a[1].| }").is_empty());
}

#[test]
fn a_numeric_key_does_not_alias_a_symbol_slot() {
    let items =
        complete("const NUM:u32=3; fn f(e:Env){e.storage().persistent().get(&NUM).unwrap().|}");
    assert!(items.is_empty());
}

#[test]
fn typing_an_if_let_pattern_does_not_introduce_a_local_before_the_expression() {
    let items = complete("fn f(){ if let Some(item) { item.| } }");
    assert!(items.is_empty());
}

#[test]
fn an_unclosed_tuple_binding_does_not_hide_outer_names() {
    let items = complete("fn f(owner:Address){ let (a, owner.req|");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn a_tuple_without_a_value_does_not_introduce_a_binding() {
    assert!(complete("fn f(){let (a,b); a.| }").is_empty());
}

#[test]
fn a_for_loop_without_an_iterator_does_not_create_a_binding() {
    assert!(complete("fn f(){for row in {row.|}}").is_empty());
}

#[test]
fn a_closure_without_the_second_bar_does_not_hide_outer_names() {
    let source = "fn f(a:Address){ x.update(k, |a: Symbol, a.require_auth()) }";
    let mut s = ready();
    open(&mut s, source);
    let hover = request(&mut s, "textDocument/hover", at(source, "require_auth"));
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Address"));
}

#[test]
fn a_match_without_an_input_is_safe_to_navigate() {
    assert!(complete("fn f(){match { Some(owner)=>owner.| }}").is_empty());
}

#[test]
fn a_partial_match_arm_has_no_bindings_until_the_arrow() {
    assert!(complete("fn f(x: Option<Address>){ match x {Some(who) = who.| }}").is_empty());
}

#[test]
fn a_blank_pattern_does_not_create_an_empty_name() {
    let source = "fn f(x:Option<Address>){ match x { Some(ref) => x.is_| }}";
    assert_eq!(labels(&complete(source)), ["is_none", "is_some"]);
}

#[test]
fn an_unknown_iterable_does_not_imply_an_element_type() {
    assert!(complete("fn f(x:Address){ for item in x {item.|} }").is_empty());
}

#[test]
fn unsupported_associated_calls_have_no_signature_help() {
    let signature = cursor(
        &mut ready(),
        "fn f(){u64::nowhere(|)}",
        "textDocument/signatureHelp",
    );
    assert!(signature.is_null());
}

#[test]
fn very_large_tuple_types_do_not_expand_without_a_limit() {
    let text = format!("fn f(a:{}){{ (a, a).| }}", "T".repeat(1030));
    assert!(complete(&text).is_empty());
}
