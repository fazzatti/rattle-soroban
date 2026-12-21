mod support;
use serde_json::json;
use support::*;

#[test]
fn folding_hides_proof_conditions_without_hiding_the_implementation() {
    let mut s = ready();
    let contract = include_str!("../../../examples/verified-counter/counter.rt");
    open(&mut s, contract);
    let request_body = json!({"textDocument":{"uri":URI}});
    let ranges = request(&mut s, "textDocument/foldingRange", request_body.clone());
    let blocks = request(&mut s, "rattle/specifications", request_body);
    let start = contract
        .lines()
        .position(|l| l.contains("fn restricted_increment"))
        .unwrap();
    assert_eq!(blocks["version"], 1);
    assert_eq!(blocks["lines"].as_array().unwrap().len(), 6);
    assert!(blocks["lines"].as_array().unwrap().contains(&json!(start)));
    let ranges = ranges.as_array().unwrap();
    let spec = ranges.iter().find(|r| r["startLine"] == start).unwrap();
    assert_eq!(spec["endLine"], start + 8);
    assert!(
        ranges
            .iter()
            .any(|r| r["startLine"] == start + 9
                && r["endLine"].as_u64().unwrap() > start as u64 + 10)
    );
    assert!(!ranges
        .iter()
        .any(|r| (start + 1..=start + 8).contains(&(r["startLine"].as_u64().unwrap() as usize))));
}

#[test]
fn specification_folding_handles_multiline_headers_nested_braces_and_comments() {
    let mut s = ready();
    open(
        &mut s,
        r##"pub fn method(
   name: String,
) -> bool
   // ensures { not a real rule }
   requires { name != r#"}"# }
   ensures {
      result == true /* } */
   }
{
   true
}"##,
    );
    let params = json!({"textDocument":{"uri":URI}});
    let ranges = request(&mut s, "textDocument/foldingRange", params.clone());
    let specs = request(&mut s, "rattle/specifications", params);
    assert_eq!(specs["lines"], json!([2]));
    assert!(ranges
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["startLine"] == 2 && r["endLine"] == 7));
}

#[test]
fn no_folds_for_fake_rules_in_literals_or_inside_functions() {
    let mut s = ready();
    open(
        &mut s,
        r#"// ensures { unrelated }
fn f() {
    let x = "requires { false }";
    if true {
        4
    }
}"#,
    );
    let specs = request(
        &mut s,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(specs["lines"], json!([]));
}

#[test]
fn incomplete_body_keeps_already_completed_specifications_collapsible() {
    let mut s = ready();
    open(&mut s, "fn f()\n  reads {}\n  modifies {}\n{\n  let x = ");
    let specs = request(
        &mut s,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(specs["lines"], json!([0]));
}

#[test]
fn a_multiline_comment_folds_independently_from_a_function() {
    let mut s = ready();
    open(
        &mut s,
        "/// A counter\n/// that increases\n/* notes */\nfn f() {\n  1\n}",
    );
    let ranges = request(
        &mut s,
        "textDocument/foldingRange",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(
        ranges[0],
        json!({"startLine":0,"endLine":1,"kind":"comment"})
    );
    assert_eq!(ranges[1]["startLine"], 3);
}

#[test]
fn a_same_line_method_body_cannot_be_hidden_by_a_specification() {
    let mut s = ready();
    open(&mut s, "fn f()\n  reads {}\n  ensures { true } { }");
    let ranges = request(
        &mut s,
        "textDocument/foldingRange",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(ranges[0]["endLine"], 1);
}

#[test]
fn an_unfinished_declaration_does_not_break_earlier_ranges() {
    let mut s = ready();
    open(&mut s, "fn f()\n  reads {}\n{}\nfn next\n");
    let ranges = request(
        &mut s,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(ranges["lines"], json!([0]));
}
