mod support;
use lsp_server::{ErrorCode, Message, Request};
use rattle_soroban_lsp::Server;
use serde_json::{json, Value};
use support::*;

fn rpc_error(server: &mut Server, method: &str, params: Value) -> i32 {
    let req = Request::new("trace".to_owned().into(), method.into(), params);
    let Some(Message::Response(response)) = server.handle(Message::Request(req)) else {
        panic!("expected response")
    };
    assert_eq!(response.id, "trace".to_owned().into());
    response.error.unwrap().code
}

#[test]
fn a_request_before_initialize_gets_the_lsp_lifecycle_error() {
    let code = rpc_error(&mut Server::default(), "textDocument/hover", json!({}));
    assert_eq!(code, ErrorCode::ServerNotInitialized as i32);
}

#[test]
fn shutdown_drops_document_state_and_stops_handling_notifications() {
    let mut server = ready();
    open(&mut server, "fn f(){}");
    assert_eq!(request(&mut server, "shutdown", Value::Null), Value::Null);
    let code = rpc_error(
        &mut server,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(code, ErrorCode::InvalidRequest as i32);
    assert!(notify(
        &mut server,
        "textDocument/didClose",
        json!({"textDocument":{"uri":URI}})
    )
    .is_none());
}

#[test]
fn malformed_requests_do_not_poison_later_valid_requests() {
    let mut server = ready();
    assert_eq!(
        rpc_error(&mut server, "textDocument/hover", json!({})),
        ErrorCode::InvalidParams as i32
    );
    open(&mut server, "fn example() {}");
    let symbols = request(
        &mut server,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(symbols[0]["name"], "example");
}

#[test]
fn unknown_methods_get_method_not_found_even_without_a_document() {
    assert_eq!(
        rpc_error(&mut ready(), "unknown/command", json!({})),
        ErrorCode::MethodNotFound as i32
    );
}

#[test]
fn initialization_can_only_happen_once() {
    assert_eq!(
        rpc_error(&mut ready(), "initialize", json!({"capabilities":{}})),
        ErrorCode::InvalidRequest as i32
    );
}

#[test]
fn closing_a_file_removes_its_symbols() {
    let mut server = ready();
    open(&mut server, "fn x() {}");
    let doc = json!({"textDocument":{"uri":URI}});
    notify(&mut server, "textDocument/didClose", doc.clone());
    assert!(request(&mut server, "textDocument/documentSymbol", doc).is_null());
}

#[test]
fn unrelated_language_documents_are_ignored() {
    let result = notify(
        &mut ready(),
        "textDocument/didOpen",
        json!({
            "textDocument":{"uri":"file:///a.rs","languageId":"rust","version":1,"text":"fn f() {}"}
        }),
    );
    assert!(result.is_none());
}

#[test]
fn incremental_replacements_are_rejected_when_full_sync_was_negotiated() {
    let mut server = ready();
    open(&mut server, "fn current() {}");
    let response = notify(
        &mut server,
        "textDocument/didChange",
        json!({
            "textDocument":{"uri":URI,"version":2},
            "contentChanges":[{"text":"bad","range":{"start":{"line":0,"character":3},"end":{"line":0,"character":10}}}]
        }),
    );
    assert_eq!(response, None);
    let items = request(
        &mut server,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(items[0]["name"], "current");
}
