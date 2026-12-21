//! Cross-check the protocol against both independent compiler inventories.
//! A missing catalog entry must fail even if the SDK JSON wasn't regenerated.
mod support;
use serde_json::Value;
use std::collections::BTreeSet;
use support::*;

#[test]
fn sdk_completion_hover_and_signature_help_agree_with_each_rust_declaration() {
    let sdk: Value = serde_json::from_str(include_str!("../src/sdk.json")).unwrap();
    let mut server = ready();
    for (owner, entry) in sdk["types"].as_object().unwrap() {
        for (name, reference) in entry["methods"].as_object().unwrap() {
            let signature = reference["signature"].as_str().unwrap();
            let instance = ["(&self", "(&mut self", "(self", "(mut self"]
                .iter()
                .any(|prefix| signature.contains(prefix));
            let receiver = if instance {
                "value.".to_owned()
            } else {
                format!("{owner}::")
            };
            let text = format!("fn f(value: {owner}) {{ {receiver}{name}() }}");
            open(&mut server, &text);
            let pos = at(&text, &format!("{name}()"));
            let items = request(&mut server, "textDocument/completion", pos.clone());
            let item = items
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["label"] == *name)
                .unwrap_or_else(|| panic!("missing {owner}.{name}"));
            assert_eq!(item["detail"], signature, "{owner}.{name}");
            assert!(item["labelDetails"]["description"].is_string());
            let hover = request(&mut server, "textDocument/hover", pos);
            let docs = hover["contents"]["value"]
                .as_str()
                .unwrap_or_else(|| panic!("missing hover for {owner}.{name}"));
            assert!(docs.contains(signature), "{owner}.{name} lost {signature}");
            assert!(
                docs.contains(reference["docs"].as_str().unwrap()),
                "{owner}.{name} has the wrong documentation"
            );
            let hints = request(&mut server, "textDocument/signatureHelp", at(&text, ") }"));
            assert_eq!(hints["signatures"][0]["label"], signature, "{owner}.{name}");
            assert_eq!(
                hints["signatures"][0]["documentation"], item["documentation"],
                "{owner}.{name}"
            );
        }
    }
}

#[test]
fn the_host_module_exposes_exactly_the_compilers_non_test_functions() {
    let items = complete("fn f() { host::| }");
    let expected: BTreeSet<_> = rattle_soroban::host_functions().map(|f| f.name).collect();
    assert_eq!(
        labels(&items).into_iter().collect::<BTreeSet<_>>(),
        expected
    );
    assert!(items.iter().all(|item| item["documentation"]
        .as_str()
        .is_some_and(|s| !s.is_empty())));
}

#[test]
fn uses_has_a_bare_host_name_while_calls_have_parameters() {
    let items = complete("fn f() uses { get_ledger_seq| } {}");
    assert_eq!(items[0]["label"], "get_ledger_sequence");
    assert!(items[0].get("insertText").is_none());
    let hint = cursor(
        &mut ready(),
        "fn f() {host::map_key_by_pos(m,|)}",
        "textDocument/signatureHelp",
    );
    assert_eq!(hint["signatures"][0]["parameters"][1]["label"], "i: u32");
}

#[test]
fn completions_for_import_paths_are_accepted_by_the_contract_parser() {
    let mut paths = vec!["soroban_sdk".to_string()];
    while let Some(module) = paths.pop() {
        let items = complete(&format!("use {module}::|;"));
        assert!(!items.is_empty(), "empty module {module}");
        for item in items {
            let name = item["label"].as_str().unwrap();
            let path = format!("{module}::{name}");
            if item["detail"] == "Soroban SDK module" {
                paths.push(path.clone());
                if name != "token" {
                    continue;
                }
            }
            let code=format!("#![dialect(Rust)]\n#![soroban]\nuse {path};\n#[contract] pub struct C;\n#[contractimpl] impl C {{pub fn ping(e:Env) -> u32 {{1}}}}");
            rattle_soroban::check_source(&code).unwrap_or_else(|err| panic!("{path}: {err}"));
        }
    }
}
