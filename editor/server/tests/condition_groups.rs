mod support;
use serde_json::json;
use support::*;

const COUNTER: &str = include_str!("../../../examples/verified-counter/counter.rt");

#[test]
fn group_and_method_blocks_can_be_folded_separately() {
    let mut s = ready();
    assert_eq!(open(&mut s, COUNTER)["diagnostics"], json!([]));
    let query = json!({"textDocument":{"uri":URI}});
    let folds = request(&mut s, "textDocument/foldingRange", query.clone());
    let data = request(&mut s, "rattle/specifications", query);
    assert_eq!(data["lines"], json!([10, 25, 31, 47, 54, 60]));
    assert_eq!(
        data["blocks"],
        json!([[10, 13], [25, 26], [31, 38], [47, 49], [54, 55], [60, 68]])
    );
    let folds = folds.as_array().unwrap();
    assert!(folds
        .iter()
        .any(|f| f["startLine"] == 10 && f["endLine"] == 13));
    assert!(folds
        .iter()
        .any(|f| f["startLine"] == 25 && f["endLine"] == 26));
    assert!(folds
        .iter()
        .any(|f| f["startLine"] == 27 && f["endLine"] == 29));
}

#[test]
fn each_use_describes_its_own_arguments() {
    let mut s = ready();
    open(&mut s, COUNTER);
    let data = request(
        &mut s,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    let hints = &data["hints"];
    assert_eq!(hints[2]["text"], "Applies 2 conditions with key = COUNT");
    assert_eq!(hints[2]["header"], json!([25, 25]));
    assert_eq!(hints[12]["text"], "Applies 2 conditions with key = GUARDED");
    assert_eq!(hints[12]["header"], json!([54, 54]));
}

#[test]
fn a_single_condition_is_singular_and_arguments_are_bound_in_order() {
    let mut s = ready();
    open(&mut s,"conditions below(n:u32, ceiling:u32) {requires { n < ceiling }}\nfn f(x:u32)\n apply { below(x, 10) }\n{}");
    let data = request(
        &mut s,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(
        data["hints"][0]["text"],
        "Applies 1 condition with n = x, ceiling = 10"
    );
}

#[test]
fn a_hover_over_apply_opens_the_original_conditions_and_parameter_bindings() {
    let mut s = ready();
    open(&mut s, COUNTER);
    let response = request(
        &mut s,
        "textDocument/hover",
        at(COUNTER, "apply { read_count(GUARDED)"),
    );
    let text = response["contents"]["value"].as_str().unwrap();
    assert!(
        text.contains("conditions read_count(key: Symbol)"),
        "{text}"
    );
    assert!(
        text.contains("ensures { result == old(instance[key]).unwrap_or(0) }"),
        "{text}"
    );
    assert!(text.contains("key = GUARDED"), "{text}");
}

#[test]
fn hovering_a_group_reference_is_equivalent_to_hovering_apply() {
    let mut s = ready();
    open(&mut s, COUNTER);
    let data = request(
        &mut s,
        "textDocument/hover",
        at(COUNTER, "read_count(COUNT)"),
    );
    let text = data["contents"]["value"].as_str().unwrap();
    assert!(
        text.contains("key = COUNT") && text.contains("reads { instance[key] }"),
        "{text}"
    );
}

#[test]
fn group_names_have_definitions_references_and_an_outline_entry() {
    let mut s = ready();
    open(&mut s, COUNTER);
    let query = at(COUNTER, "read_count(GUARDED)");
    let go = request(&mut s, "textDocument/definition", query.clone());
    assert_eq!(go["range"]["start"]["line"], 10);
    let refs = request(&mut s, "textDocument/references", query);
    assert_eq!(refs.as_array().unwrap().len(), 2);
    let outline = request(
        &mut s,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert!(outline
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["name"] == "read_count"));
}

#[test]
fn group_parameter_definitions_are_scoped_to_the_group() {
    let source = "conditions small(n:u32) {\n requires { n < 4 }\n}\nfn f(n:u32)\n apply { small(n) }\n{ n }";
    let mut s = ready();
    open(&mut s, source);
    let inside = request(&mut s, "textDocument/definition", at(source, "n < 4"));
    assert_eq!(inside["range"]["start"]["line"], 0);
    let outside = request(&mut s, "textDocument/definition", at(source, "n) }"));
    assert_eq!(outside["range"]["start"]["line"], 3);
}

#[test]
fn a_group_signature_shows_the_type_at_the_current_argument() {
    let response = cursor(&mut ready(),"conditions rule(n:u32,signer:Address){requires_auth {signer}}\nfn f() apply { rule(1, |) } {}", "textDocument/signatureHelp");
    assert_eq!(response["activeParameter"], 1);
    assert_eq!(
        response["signatures"][0]["parameters"][1]["label"],
        "signer:Address"
    );
}

#[test]
fn apply_suggests_only_declared_groups_and_does_not_call_a_constant() {
    let items = complete("conditions READ_ONLY { modifies {} }\nconditions check(x:u32) { requires { x > 0 } }\nfn f() apply { | } {}");
    assert_eq!(labels(&items), ["READ_ONLY", "check"]);
    assert!(items[0]["insertText"].is_null());
    assert_eq!(items[1]["insertText"], "check($0)");
}

#[test]
fn an_apply_argument_lists_only_method_inputs_and_constants() {
    let items = complete("const LIMIT:u32=1;\nconditions low(x:u32) { requires { x > 0 } }\nfn f(env:Env,amount:u32) apply { low(|) } {}");
    assert_eq!(labels(&items), ["LIMIT", "amount"]);
}

#[test]
fn groups_are_not_suggested_as_runtime_functions() {
    let items = complete("conditions SIGNED { reads {} }\nfn f() { SIG| }");
    assert!(!labels(&items).contains(&"SIGNED"));
}

#[test]
fn conditions_offer_rule_completions_without_recursive_application() {
    let items = complete("conditions SIGNED {\n | \n}\nfn f(){}");
    assert!(labels(&items).contains(&"requires_auth"));
    assert!(!labels(&items).contains(&"apply"));
}

#[test]
fn method_rules_offer_apply_as_a_snippet() {
    let items = complete("fn f()\n ap|\n{}");
    assert_eq!(items[0]["insertText"], "apply { $0 }");
}

#[test]
fn group_rules_cannot_hide_an_error_in_the_editor() {
    let source = "#![no_std]\nconditions checked(x:u32) {\n ensures { result == x }\n}\n#[contract]\npub fn identity(n:i32) -> i32\n apply { checked(n) }\n{ n }";
    let errors = open(&mut ready(), source);
    let error = &errors["diagnostics"][0];
    assert_eq!(error["range"]["start"]["line"], 6);
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("defined on line 2"));
}

#[test]
fn an_incomplete_or_mismatched_application_never_claims_a_binding() {
    let source = "conditions test(x:u32) { reads {} }\nfn f()\n apply { unknown }\n apply { test }\n apply { test(3), test(4) }\n apply { test() }\n{}";
    let mut s = ready();
    open(&mut s, source);
    let data = request(
        &mut s,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(data["hints"], json!([]));
}

#[test]
fn an_invalid_empty_definition_has_no_application_summary() {
    let mut s = ready();
    open(&mut s, "conditions empty {}\nfn f()\n apply { empty }\n{}");
    let data = request(
        &mut s,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(data["hints"], json!([]));
}

#[test]
fn partial_group_declarations_do_not_confuse_the_outline() {
    let mut s = ready();
    open(&mut s, "conditions test(x:u32)\nfn f() {}");
    let data = request(
        &mut s,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(data[0]["name"], "f");
}

#[test]
fn an_unclosed_group_does_not_create_an_out_of_bounds_fold() {
    let mut s = ready();
    open(&mut s, "conditions test {\n  reads {}\n");
    let data = request(
        &mut s,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(data["lines"], json!([]));
    assert_eq!(data["hints"][0]["text"], "No storage reads allowed");
}

#[test]
fn the_rewards_guide_combines_a_parameterless_group_and_a_bound_group_on_one_header() {
    let source = include_str!("../../../compiler/soroban.md")
        .split("```rust\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap())
        .find(|block| block.contains("pub struct Rewards;"))
        .unwrap();
    let mut server = ready();
    assert_eq!(open(&mut server, source)["diagnostics"], json!([]));
    let report = request(
        &mut server,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    let line = source
        .lines()
        .position(|line| line.contains("pub fn bonus"))
        .unwrap();
    let hints: Vec<_> = report["hints"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|hint| hint["header"] == json!([line, line]))
        .map(|hint| hint["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        hints,
        [
            "Applies 2 conditions",
            "Applies 2 conditions with points = amount, limit = 100",
            "Must return amount + 10"
        ]
    );
}
