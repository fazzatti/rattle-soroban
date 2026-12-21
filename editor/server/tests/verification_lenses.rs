//! The editor offers a manual proof only for real compiler entry points.
mod support;
use serde_json::json;
use support::*;

#[test]
fn counter_lenses_point_at_function_names_and_the_checked_document_version() {
    let mut s = ready();
    let source = include_str!("../../../examples/verified-counter/counter.rt");
    open(&mut s, source);
    let items = request(
        &mut s,
        "textDocument/codeLens",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(items.as_array().unwrap().len(), 5, "{items}");
    assert_eq!(
        items[1]["range"]["start"],
        at(source, "increment(")["position"]
    );
    assert_eq!(
        items[1]["command"],
        json!({
            "title":"Verify increment","command":"rattle.verifyFunction",
            "arguments":[{"uri":URI,"version":1,"name":"increment"}]
        })
    );
    assert_eq!(items[2]["command"]["title"], "Verify __constructor");
}

#[test]
fn helpers_and_interface_declarations_do_not_get_their_own_actions() {
    let mut s = ready();
    let source = "#![dialect(Rust)] #![soroban]
        #[contractclient] trait Counter { fn run(x: u32) -> u32; }
        fn identity(x:u32) -> u32 { x }
        #[contract] pub fn run(x:u32) -> u32 ensures { result == x } { identity(x) }";
    let diagnostics = open(&mut s, source);
    assert_eq!(diagnostics["diagnostics"], json!([]), "{diagnostics}");
    let items = request(
        &mut s,
        "textDocument/codeLens",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["command"]["title"], "Verify run");
}

#[test]
fn the_next_edit_replaces_old_proof_links() {
    let mut s = ready();
    open(
        &mut s,
        include_str!("../../../examples/verified-counter/counter.rt"),
    );
    notify(
        &mut s,
        "textDocument/didChange",
        json!({
            "textDocument":{"uri":URI,"version":2},
            "contentChanges":[{"text":"#![dialect(Rust)] #[total] pub fn id(x:u32) -> u32 ensures { result == x } { x }"}]
        }),
    );
    let items = request(
        &mut s,
        "textDocument/codeLens",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(
        items[0]["command"]["arguments"],
        json!([{"uri":URI,"version":2,"name":"id"}])
    );
}
