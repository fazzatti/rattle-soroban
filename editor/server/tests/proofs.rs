//! Check proof vocabulary through the editor protocol, including refactors
//! that deliberately need an explicit choice and a new verification run.
mod support;
use serde_json::{json, Value};
use support::*;

const VAULT: &str = include_str!("../../../examples/vault/vault.rt");
const NFT: &str = include_str!("../../../examples/collectible/collectible.rt");
const TOKEN: &str = include_str!("../../../examples/sep41/token.rt");

fn actions(source: &str, needle: &str) -> Vec<Value> {
    let mut server = ready();
    open(&mut server, source);
    let pos = at(source, needle)["position"].clone();
    let v = request(
        &mut server,
        "textDocument/codeAction",
        json!({
            "textDocument":{"uri":URI}, "range":{"start":pos,"end":pos}, "context":{"diagnostics":[]}
        }),
    );
    v.as_array()
        .unwrap()
        .iter()
        .map(|action| {
            let edit = &action["edit"]["documentChanges"][0];
            assert_eq!(edit["textDocument"], json!({"uri":URI,"version":1}));
            assert_eq!(action["kind"], "refactor.rewrite");
            edit["edits"][0]["newText"].clone()
        })
        .collect()
}

#[test]
fn named_quotes_stay_local_and_have_a_type() {
    let mut server = ready();
    open(&mut server, VAULT);
    let p = at(VAULT, "held) }");
    let help = request(&mut server, "textDocument/hover", p.clone());
    assert!(
        help.to_string().contains("response(held) -> i128"),
        "{help}"
    );
    let dest = request(&mut server, "textDocument/definition", p.clone());
    assert_eq!(
        dest["range"]["start"],
        at(VAULT, "held: token")["position"],
        "{dest}"
    );
    let mut query = p;
    query["context"] = json!({"includeDeclaration":true});
    let refs = request(&mut server, "textDocument/references", query);
    assert_eq!(refs.as_array().unwrap().len(), 2, "{refs}");
    let pos = at(VAULT, "held) }");
    let values = request(&mut server, "textDocument/completion", pos);
    assert_eq!(labels(values.as_array().unwrap()), ["held"]);
}

#[test]
fn proof_library_and_aggregates_offer_help() {
    let mut s = ready();
    open(&mut s, TOKEN);
    for (name, word) in [
        ("rattle::", "Proof-only"),
        ("proof::", "Proof-only"),
        ("grant};", "Built-in"),
        ("sum(Balance)", "Mathematical sum"),
        ("burned(Burn)", "Cumulative"),
        ("keys(Balance)", "All typed keys"),
        ("move_exact(", "Debit and credit"),
    ] {
        let v = request(&mut s, "textDocument/hover", at(TOKEN, name));
        assert!(v.to_string().contains(word), "{name}: {v}");
    }
    let items =
        complete("use rattle::proof::grant; #[contract] pub fn take() apply { grant::| } {}");
    assert!(labels(&items).contains(&"spend"));
    assert!(labels(&items).contains(&"split_or_zero"));
    assert!(!labels(&items).contains(&"issue"));
}

#[test]
fn suggestions_are_versioned_and_stop_when_identity_is_proved() {
    let old = NFT.replace(
        "ensures { result.is_none() || result.unwrap() == old(Approved[token_id]) }",
        "",
    );
    let options = actions(&old, "get_approved(env");
    assert!(
        options
            .iter()
            .any(|a| a.to_string().contains("old(Approved[token_id])")),
        "{options:?}"
    );
    assert!(options.contains(&json!("renews")));
    assert!(!actions(NFT, "get_approved(env")
        .iter()
        .any(|a| a.to_string().contains("result.unwrap()")));
    let plain = VAULT
        .replacen("held: token::balance", "token::balance", 1)
        .replacen("response(held)", "response(0)", 1);
    assert!(actions(&plain, "total_assets(env").contains(&json!("quote: ")));
    assert!(actions(TOKEN, "use rattle").is_empty());
    let data = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn amount_value(amount: u32) -> u32 ensures { result == amount } { amount }"#;
    let edits = actions(data, "amount_value");
    for suggestion in ["reads {}", "cover { amount == 0 }"] {
        assert!(
            edits
                .iter()
                .any(|a| a.as_str().unwrap().trim() == suggestion),
            "{edits:?}"
        );
    }
}

#[test]
fn expanding_a_shared_rule_keeps_its_plain_language_scope() {
    let counter = include_str!("../../../examples/verified-counter/counter.rt");
    let mut s = ready();
    open(&mut s, counter);
    let help = request(
        &mut s,
        "textDocument/hover",
        at(counter, "reads { instance[key]"),
    );
    let md = help["contents"]["value"].as_str().unwrap();
    assert!(
        md.contains("May read only key from instance storage"),
        "{md}"
    );
    assert!(md.contains("Expanded obligations"), "{md}");
    let mut s = ready();
    open(&mut s, TOKEN);
    let help = request(
        &mut s,
        "textDocument/hover",
        at(TOKEN, "apply { fungible::move_exact"),
    );
    let md = help["contents"]["value"].as_str().unwrap();
    assert!(
        md.contains("traps_if") && md.contains("ensures") && md.contains("confines"),
        "{md}"
    );
}

#[test]
fn incomplete_invariants_and_out_of_date_positions_do_not_offer_edits() {
    let mut s = ready();
    open(&mut s, "invariant {\n");
    let doc = json!({"textDocument":{"uri":URI}});
    let parts = request(&mut s, "rattle/specifications", doc.clone());
    assert_eq!(parts["lines"], json!([]));
    assert_eq!(request(&mut s, "textDocument/codeAction", doc), json!([]));
    open(&mut s, NFT);
    let help = request(&mut s, "textDocument/hover", at(NFT, "invariant {"));
    assert!(help.to_string().contains("every writer"), "{help}");
    let mut s = ready();
    let code = "fn f(m:Map<Address,u32>){m.keys()}";
    open(&mut s, code);
    let h = request(&mut s, "textDocument/hover", at(code, "keys()"));
    assert!(h.to_string().contains("pub fn keys(&self)"), "{h}");
}
