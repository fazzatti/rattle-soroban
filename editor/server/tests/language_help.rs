//! Public protocol examples beyond the environment handle.
mod support;
use support::*;

#[test]
fn primitive_integer_hover_identifies_the_width_and_signedness() {
    let response = cursor(&mut ready(), "fn f(amount: i1|28) {}", "textDocument/hover");
    let text = response["contents"]["value"].as_str().unwrap();
    assert!(text.contains("signed 128-bit"));
    assert!(text.contains("primitive.i128.html"));
}

#[test]
fn integer_constants_are_documented_and_use_the_receivers_width() {
    let response = cursor(&mut ready(), "fn f() { u32::M|AX }", "textDocument/hover");
    let text = response["contents"]["value"].as_str().unwrap();
    assert!(text.contains("4294967295") || text.contains("4_294_967_295"));
    let entries = complete("fn f() { i128::BI| }");
    assert_eq!(labels(&entries), ["BITS"]);
    assert!(entries[0]["detail"].as_str().unwrap().contains("128"));
}

#[test]
fn checked_power_and_saturating_multiply_explain_their_overflow_behavior() {
    let items = complete("fn f(n: i128) { n.| }");
    let power = items.iter().find(|i| i["label"] == "checked_pow").unwrap();
    assert_eq!(power["labelDetails"]["description"], "Option<i128>");
    assert!(power["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("overflow"));
    let mul = items
        .iter()
        .find(|i| i["label"] == "saturating_mul")
        .unwrap();
    assert_eq!(mul["labelDetails"]["description"], "i128");
    assert!(mul["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("limit"));
}

#[test]
fn rust_option_method_signature_has_an_explanation() {
    let sig = cursor(
        &mut ready(),
        "fn f(x: Option<Address>) { x.ok_or(|) }",
        "textDocument/signatureHelp",
    );
    let text = sig["signatures"][0]["documentation"]["value"]
        .as_str()
        .unwrap();
    assert!(text.contains("None") && text.contains("Err"));
}

#[test]
fn result_and_constructors_are_documented() {
    let result = cursor(
        &mut ready(),
        "fn f() -> Res|ult<u32, Error> { Ok(4) }",
        "textDocument/hover",
    );
    assert!(result["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Result<T, E>"));
    let err = cursor(
        &mut ready(),
        "fn f() { Er|r(Failure::Missing) }",
        "textDocument/hover",
    );
    assert!(err["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Result"));
}

#[test]
fn an_alias_keeps_the_declared_name_and_exposes_sdk_operations() {
    let items = complete("type Owner = Address; fn f(owner: Owner) { owner.req| }");
    assert!(labels(&items).contains(&"require_auth"));
    let result = cursor(
        &mut ready(),
        "type Owner = Address; fn f(ow|ner: Owner) {}",
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("owner: Owner") && text.contains("soroban_sdk::Address"));
}

#[test]
fn grouped_imports_offer_public_sdk_items_with_descriptions() {
    let items = complete("use soroban_sdk::{contract, Add|};");
    let address = items.iter().find(|i| i["label"] == "Address").unwrap();
    assert!(address["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("soroban_sdk::Address"));
    assert!(address.get("insertText").is_none());
}

#[test]
fn token_module_completes_its_client_types_without_call_syntax() {
    let items = complete("use soroban_sdk::token::|;");
    assert!(labels(&items).contains(&"TokenClient"));
    assert!(labels(&items).contains(&"StellarAssetClient"));
    assert!(!labels(&items).contains(&"transfer"));
}

#[test]
fn rust_keywords_explain_the_contract_context() {
    let value = cursor(
        &mut ready(),
        "pub fn f() { let m|ut x = 0u32; }",
        "textDocument/hover",
    );
    assert!(value["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("mutable"));
}

#[test]
fn sdk_attribute_completions_and_hovers_describe_the_contract() {
    let items = complete("#[contractim|]");
    assert!(items[0]["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("public"));
    let value = cursor(
        &mut ready(),
        "#[contra|ctevent] struct Issued { n: u32 }",
        "textDocument/hover",
    );
    assert!(value["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("event"));
}

#[test]
fn sdk_macro_calls_show_the_signature_at_the_cursor() {
    let sig = cursor(
        &mut ready(),
        "fn f(e: Env) { assert_with_error!(&e, true, |) }",
        "textDocument/signatureHelp",
    );
    assert_eq!(sig["activeParameter"], 2);
    assert!(sig["signatures"][0]["label"]
        .as_str()
        .unwrap()
        .contains("assert_with_error!"));
}

#[test]
fn rust_macro_expansion_is_documented_without_running_it() {
    let result = cursor(
        &mut ready(),
        "fn f() { debug_ass|ert!(true); }",
        "textDocument/hover",
    );
    assert!(result["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("release"));
}

#[test]
fn a_vector_literal_carries_the_element_type_through_first_and_unwrap() {
    let items = complete(
        "fn f(e: Env, who: Address) { let owners = vec![&e, who]; owners.first().unwrap().| }",
    );
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn storage_is_typed_from_the_compiler_when_the_key_is_named_in_a_rule() {
    let src = include_str!("../../../examples/invoice/invoice.rt");
    let mut server = ready();
    open(&mut server, src);
    let result = request(
        &mut server,
        "textDocument/hover",
        at(src, "Invoices[id].payer"),
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(
        text.contains("persistent") && text.contains("Invoice") && text.contains("u64"),
        "{text}"
    );
}

#[test]
fn a_declared_client_has_constructor_details() {
    let result = cursor(
        &mut ready(),
        r#"#[contractclient(name = "LedgerClient")] trait Registry { fn f(owner:Address); }
        fn g(env:Env, addr: Address){ LedgerClient::ne|w(&env, &addr) }"#,
        "textDocument/hover",
    );
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("LedgerClient") && text.contains("address: &Address"));
}

#[test]
fn event_publication_explains_the_receiver() {
    let result = cursor(&mut ready(), "#[contractevent] struct Funded { value: u32 } fn f(e: Env) { Funded { value: 1 }.pub|lish(&e); }", "textDocument/hover");
    let text = result["contents"]["value"].as_str().unwrap();
    assert!(text.contains("Funded") && text.contains("publish"));
}

#[test]
fn clones_on_references_keep_the_documented_value_type() {
    let result = cursor(
        &mut ready(),
        "fn f(who: &Address) { who.clo|ne() }",
        "textDocument/hover",
    );
    assert!(result["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("-> Address"));
}

#[test]
fn conversions_to_the_host_value_are_available_on_contract_data() {
    let items =
        complete("#[contracttype] struct Receipt { amount: i128 } fn f(r: Receipt) { r.into_| }");
    let call = items.iter().find(|i| i["label"] == "into_val").unwrap();
    assert_eq!(call["labelDetails"]["description"], "Val");
    assert!(call["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("Val"));
}

#[test]
fn a_host_value_has_type_conversion_information() {
    let result = cursor(
        &mut ready(),
        "fn f(v: Val) { let n: u32 = v.as_ty|pe(); }",
        "textDocument/hover",
    );
    assert!(result["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("type"));
}

#[test]
fn shorthand_response_uses_the_declared_return_type() {
    let src = include_str!("../../../compiler/tests/fixtures/fallible_client.rt").replacen(
        "response(0).is_ok",
        "response(0).is_|ok",
        1,
    );
    let items = complete(&src);
    assert!(labels(&items).contains(&"is_ok"));
}

#[test]
fn a_range_in_a_rule_does_not_turn_an_argument_into_a_field() {
    let items = complete("fn f(addrs: Vec<Address>) { for i in 0..addrs.| { } }");
    assert!(labels(&items).contains(&"len"));
    let name = cursor(
        &mut ready(),
        "fn f(addrs: Vec<Address>) { for i in 0..add|rs.len() { } }",
        "textDocument/hover",
    );
    assert!(name["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Vec<Address>"));
}
