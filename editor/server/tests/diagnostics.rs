mod support;
use serde_json::json;
use support::*;

#[test]
fn live_checks_distinguish_external_interfaces_from_invalid_imports() {
    let sample = include_str!("../../../compiler/tests/parity/files/contract.rt");
    for text in [
        sample.to_owned(),
        sample.replace("soroban_sdk::contractimport!", "contractimport!"),
        sample.replace("rates", "pricing"),
    ] {
        let response = open(&mut ready(), &text);
        let entries = response["diagnostics"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        let item = &entries[0];
        assert_eq!(item["severity"], 3, "{response}");
        assert_eq!(
            item["range"]["start"],
            at(&text, "contractimport!")["position"]
        );
        let message = item["message"].as_str().unwrap();
        assert!(message.contains("Wasm file") && message.contains("Verify Current Contract"));
    }
    for text in [
        sample.replace("use rates::", "use missing::"),
        sample.replace("soroban_sdk::contractimport!", "other::contractimport!"),
        sample.replace("file = \"rates.wasm\"", "file = 9"),
        sample.replace(
            "file = \"rates.wasm\"",
            "file = make(file = \"rates.wasm\")",
        ),
        sample
            .replace(
                "mod rates {",
                "mod rates { /* contractimport!(file = \"other.wasm\") */",
            )
            .replace("soroban_sdk::contractimport!", "another!"),
        format!("{sample}("),
    ] {
        let response = open(&mut ready(), &text);
        assert_eq!(response["diagnostics"][0]["severity"], 1, "{response}");
    }
}

#[test]
fn reads_unsaved_source_and_reports_a_type_error() {
    let mut server = ready();
    let params = open(
        &mut server,
        "#![no_std]\n#[contract] pub fn count() -> u32 {\n    true\n}",
    );
    assert_eq!(params["version"], 1);
    assert_eq!(params["uri"], URI);
    let d = &params["diagnostics"][0];
    assert_eq!(d["severity"], 1);
    assert_eq!(
        d["range"],
        json!({"start":{"line":2,"character":4},"end":{"line":2,"character":8}})
    );
    assert!(
        d["message"]
            .as_str()
            .unwrap()
            .contains("expected U32, got Bool"),
        "{params}"
    );
}

#[test]
fn clear_after_fix_ignores_a_late_old_version() {
    let mut s = ready();
    let bad = open(&mut s, "oops");
    assert_eq!(bad["diagnostics"].as_array().unwrap().len(), 1);
    let fixed = include_str!("../../../examples/verified-counter/counter.rt");
    let clean = notify(
        &mut s,
        "textDocument/didChange",
        json!({"textDocument":{"uri":URI,"version":3},"contentChanges":[{"text":fixed}]}),
    )
    .unwrap();
    assert_eq!(clean["diagnostics"], json!([]));
    assert_eq!(clean["version"], 3);
    assert!(notify(
        &mut s,
        "textDocument/didChange",
        json!({"textDocument":{"uri":URI,"version":2},"contentChanges":[{"text":"oops"}]})
    )
    .is_none());
    let clear = notify(
        &mut s,
        "textDocument/didClose",
        json!({"textDocument":{"uri":URI}}),
    )
    .unwrap();
    assert_eq!(clear, json!({"uri":URI,"diagnostics":[]}));
}

#[test]
fn a_well_typed_but_false_claim_does_not_trigger_a_background_proof() {
    let mut s = ready();
    let result = open(
        &mut s,
        include_str!("../../../examples/verification-failures/wrong-increment.rt"),
    );
    assert_eq!(result["diagnostics"], json!([]));
}

#[test]
fn whitespace_is_quiet_in_a_new_document() {
    assert_eq!(open(&mut ready(), "\r\n\t ")["diagnostics"], json!([]));
}

#[test]
fn a_mismatched_closer_has_a_one_character_range() {
    let result = open(&mut ready(), "fn test() {\n    let x = (3];\n}");
    let d = &result["diagnostics"][0];
    assert_eq!(d["range"]["start"], json!({"line":1,"character":14}));
    assert_eq!(d["message"], "Mismatched delimiter. Expected ).");
}

#[test]
fn unbalanced_closing_delimiters_do_not_crash_the_parser() {
    let result = open(&mut ready(), "}");
    assert_eq!(
        result["diagnostics"][0]["message"],
        "Unexpected closing delimiter."
    );
}

#[test]
fn unclosed_comment_points_to_the_opening_marker() {
    let result = open(&mut ready(), "// header\n  /* comment");
    let d = &result["diagnostics"][0];
    assert_eq!(d["range"]["start"], json!({"line":1,"character":2}));
    assert_eq!(d["range"]["end"]["character"], 4);
    assert!(d["message"].as_str().unwrap().contains("*/"));
}

#[test]
fn unclosed_string_is_reported_before_missing_outer_braces() {
    let result = open(&mut ready(), "fn f() { \"unfinished");
    assert_eq!(
        result["diagnostics"][0]["message"],
        "Unclosed string literal."
    );
}

#[test]
fn compiler_errors_name_the_unknown_binding_not_the_whole_line() {
    let text =
        "#![no_std]\n#[contract] pub fn f() -> u32 {\n   let answer: u32 = missing;\n   answer\n}";
    let result = open(&mut ready(), text);
    let d = &result["diagnostics"][0];
    assert_eq!(d["message"], "unknown value missing", "{result}");
    assert_eq!(d["range"]["start"], at(text, "missing")["position"]);
    assert_eq!(d["range"]["end"]["character"], 28);
}

#[test]
fn normalized_math_and_non_bmp_comments_preserve_the_original_position() {
    let text="#![no_std]\n#[contract] pub fn f(x: u32) -> u32\n    ensures { /* 🚀 */ result ≡ x + @ }\n{ x }";
    let result = open(&mut ready(), text);
    assert_eq!(
        result["diagnostics"][0]["range"]["start"],
        at(text, "@")["position"],
        "{result}"
    );
}

#[test]
fn documents_over_the_live_check_limit_explain_the_limit() {
    let result = open(&mut ready(), &" ".repeat(512 * 1024 + 1));
    assert!(result["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("512 KiB"));
}

#[test]
fn deeply_nested_input_is_limited_before_compiler_recursion() {
    let result = open(
        &mut ready(),
        &format!("fn deep(){{{}0{}}}", "(".repeat(100), ")".repeat(100)),
    );
    assert!(result["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("too complex"));
}

#[test]
fn a_missing_contract_method_is_reported_even_without_an_expression_span() {
    let result = open(&mut ready(), "#![no_std]\n#[contract] pub struct Counter;");
    let d = &result["diagnostics"][0];
    assert_eq!(d["range"]["start"]["line"], 0);
    assert!(
        d["message"].as_str().unwrap().contains("contract"),
        "{result}"
    );
}

#[test]
fn a_comment_alone_in_a_new_document_has_no_spurious_error() {
    let result = open(&mut ready(), "// Preparing a new method.\n");
    assert_eq!(result["diagnostics"], json!([]));
}

#[test]
fn an_unknown_parameter_type_is_marked_at_the_type_name() {
    let text = "#![no_std]\n#[contract] pub fn f(user: Adress) -> u32 { 1 }";
    let result = open(&mut ready(), text);
    let d = &result["diagnostics"][0];
    assert_eq!(
        d["range"]["start"],
        at(text, "Adress")["position"],
        "{result}"
    );
}

#[test]
fn invalid_integer_suffixes_fall_back_to_the_expression_line() {
    let result = open(
        &mut ready(),
        "#![no_std]\n#[contract] pub fn f() -> u32 {\n    1coins\n}",
    );
    let d = &result["diagnostics"][0];
    assert_eq!(d["message"], "unknown integer suffix", "{result}");
    assert_eq!(d["range"]["start"], json!({"line":2,"character":4}));
}
