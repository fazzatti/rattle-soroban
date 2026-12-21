mod support;
use serde_json::json;
use support::*;

#[test]
fn outline_groups_methods_under_the_impl_and_fields_under_the_event() {
    let mut s = ready();
    open(
        &mut s,
        include_str!("../../../examples/verified-counter/counter.rt"),
    );
    let result = request(
        &mut s,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    let outline = result.as_array().unwrap();
    let counter = outline
        .iter()
        .find(|v| v["name"] == "impl Counter")
        .unwrap();
    assert_eq!(counter["children"].as_array().unwrap().len(), 5);
    assert_eq!(counter["children"][4]["name"], "restricted_increment");
    assert_eq!(counter["children"][4]["kind"], 6);
    assert_eq!(
        counter["children"][4]["selectionRange"]["start"]["character"],
        11
    );
    let event = outline.iter().find(|v| v["name"] == "Increment").unwrap();
    assert_eq!(event["kind"], 24);
    assert_eq!(event["children"][0]["name"], "value");
    assert!(outline.iter().all(|v| v["name"] != "next"));
}

#[test]
fn definition_uses_utf16_columns_in_crlf_text_on_both_ends() {
    let src = "/* 🪐 */ const COUNT: u32 = 0;\r\nfn get() { /* 🛠 */ CO|UNT }";
    let def = cursor(&mut ready(), src, "textDocument/definition");
    assert_eq!(def["uri"], URI);
    assert_eq!(def["range"]["start"], json!({"line":0,"character":15}));
    assert_eq!(def["range"]["end"]["character"], 20);
}

#[test]
fn nested_shadowing_resolves_only_in_its_own_block() {
    let src = "fn f(x: Address) {\n  if true {\n    let x = 1;\n    x\n  }\n  |x\n}";
    let def = cursor(&mut ready(), src, "textDocument/definition");
    assert_eq!(def["range"]["start"], json!({"line":0,"character":5}));
}

#[test]
fn a_reference_inside_a_local_initializer_resolves_the_previous_binding() {
    let src = "fn f(n: u32) {\n    let n = |n + 1;\n    n\n}";
    let def = cursor(&mut ready(), src, "textDocument/definition");
    assert_eq!(def["range"]["start"]["line"], 0);
}

#[test]
fn references_include_specs_but_skip_comments_strings_and_other_bindings() {
    let mut s = ready();
    let src="fn inc(x: u32) -> u32\n ensures { result == x + 1 }\n{ x + 1 /* x */ }\nfn other(x:u32) { let msg = \"x\"; x }";
    open(&mut s, src);
    let mut params = at(src, "x: u32");
    params["context"] = json!({"includeDeclaration":false});
    let refs = request(&mut s, "textDocument/references", params);
    assert_eq!(refs.as_array().unwrap().len(), 2);
    assert_eq!(refs[0]["range"]["start"]["line"], 1);
    assert_eq!(refs[1]["range"]["start"]["line"], 2);
}

#[test]
fn enum_variant_definition_is_qualified_by_the_enum() {
    let src = "enum Left { Missing = 1 }\nenum Right { Missing = 2 }\nfn f(){ Right::|Missing }";
    let def = cursor(&mut ready(), src, "textDocument/definition");
    assert_eq!(def["range"]["start"]["line"], 1);
}

#[test]
fn local_hover_includes_signature_and_documentation() {
    let src = "/// Returns a new count.\nfn inc(x: u32) -> u32 { x + 1 }\nfn call(){ |inc(0) }";
    let hover = cursor(&mut ready(), src, "textDocument/hover");
    let value = hover["contents"]["value"].as_str().unwrap();
    assert!(value.contains("fn inc(x: u32) -> u32"), "{value}");
    assert!(value.contains("Returns a new count."));
}

#[test]
fn hover_describes_the_actual_read_frame_default() {
    let hover = cursor(
        &mut ready(),
        "fn f()\n  re|ads {}\n{}",
        "textDocument/hover",
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Omitting the clause permits reads"));
}

#[test]
fn definition_of_self_finds_the_contract_struct() {
    let src = "pub struct Vault;\nimpl Vault { fn x(){ |Self::count() } fn count(){} }";
    let value = cursor(&mut ready(), src, "textDocument/definition");
    assert_eq!(value["range"]["start"], json!({"line":0,"character":11}));
}

#[test]
fn undefined_symbols_do_not_produce_unrelated_references() {
    let value = cursor(
        &mut ready(),
        "fn f(){ let x = |absent; }",
        "textDocument/references",
    );
    assert_eq!(value, json!([]));
}

#[test]
fn hover_of_inferred_local_shows_its_storage_class() {
    let src = "fn get(env: Env){ let entries = env.storage().persistent(); |entries.has(&key) }";
    let value = cursor(&mut ready(), src, "textDocument/hover");
    assert!(value["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("let entries: Persistent"));
}

#[test]
fn result_hover_uses_the_return_type_of_this_function() {
    let value = cursor(
        &mut ready(),
        "fn get() -> u128 ensures { |result > 0 } { 1 }",
        "textDocument/hover",
    );
    assert!(value["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("result: u128"));
}

#[test]
fn old_hover_explains_the_pre_state() {
    let value = cursor(
        &mut ready(),
        "fn f() ensures { |old(x) == 1 } {}",
        "textDocument/hover",
    );
    assert!(value["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("at entry"));
}

#[test]
fn untrusted_doc_comments_cannot_turn_into_markdown_links() {
    let value = cursor(
        &mut ready(),
        "/// [do this](command:workbench.action.closeAllEditors)\nfn f(){} fn g(){|f()}",
        "textDocument/hover",
    );
    let text = value["contents"]["value"].as_str().unwrap();
    assert!(!text.contains("](command:"));
    assert!(text.contains("\\[do this\\]"));
}

#[test]
fn outline_retains_aliases_static_slots_variants_and_trait_methods() {
    let mut s = ready();
    open(&mut s,"type Amount = i128;\n#[instance] static Admin: Address;\n#[contractclient] trait Token { fn total() -> Amount; }\nenum Status { Open, Closed }\nfn read(){}");
    let outline = request(
        &mut s,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(outline[0]["detail"], "i128");
    assert_eq!(outline[1]["name"], "Admin");
    assert_eq!(outline[2]["children"][0]["name"], "total");
    assert_eq!(outline[3]["children"][1]["name"], "Closed");
    assert_eq!(outline[4]["name"], "read");
}

#[test]
fn an_incomplete_field_does_not_remove_later_fields() {
    let mut s = ready();
    open(
        &mut s,
        "struct Position { pub owner: Address, #[topic], assets: i128 }",
    );
    let outline = request(
        &mut s,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    let fields = outline[0]["children"].as_array().unwrap();
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0]["name"], "owner");
    assert_eq!(fields[1]["name"], "assets");
}

#[test]
fn a_long_doc_comment_is_bounded() {
    let src = format!(
        "{}fn target(){{}} fn f(){{|target()}}",
        "/// field docs\n".repeat(50)
    );
    let value = cursor(&mut ready(), &src, "textDocument/hover");
    assert_eq!(
        value["contents"]["value"]
            .as_str()
            .unwrap()
            .matches("field docs")
            .count(),
        32
    );
}

#[test]
fn adjacent_brackets_are_not_mistaken_for_attributes() {
    let mut s = ready();
    open(&mut s, "[1,2] struct Event { count: u32 }");
    let outline = request(
        &mut s,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(outline[0]["name"], "Event");
}

#[test]
fn partial_bindings_do_not_hide_the_surrounding_method() {
    let mut s = ready();
    open(&mut s, "fn f(){ let _:u32 = 0; let count: = ; let }");
    let outline = request(
        &mut s,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(outline[0]["name"], "f");
}

#[test]
fn a_stray_unmatched_bracket_does_not_hide_the_next_symbol() {
    let mut s = ready();
    open(&mut s, "] struct Data { owner: Address }");
    let outline = request(
        &mut s,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(outline[0]["name"], "Data");
}
