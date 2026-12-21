#![allow(dead_code)] // Individual integration suites share a protocol client.
use lsp_server::{Message, Notification, Request};
use rattle_soroban_lsp::Server;
use serde_json::{json, Value};

pub const URI: &str = "file:///tmp/project/counter.rt";

pub fn request(s: &mut Server, method: &str, params: Value) -> Value {
    let answer = s
        .handle(Message::Request(Request::new(
            17.into(),
            method.to_owned(),
            params,
        )))
        .unwrap();
    let Message::Response(response) = answer else {
        panic!("expected a response")
    };
    assert_eq!(response.id, 17.into());
    assert!(response.error.is_none(), "{:?}", response.error);
    response.result.unwrap()
}

pub fn notify(s: &mut Server, method: &str, params: Value) -> Option<Value> {
    s.handle(Message::Notification(Notification::new(
        method.to_owned(),
        params,
    )))
    .map(|m| {
        let Message::Notification(n) = m else {
            panic!("expected a notification")
        };
        assert_eq!(n.method, "textDocument/publishDiagnostics");
        n.params
    })
}

pub fn open(s: &mut Server, text: &str) -> Value {
    notify(
        s,
        "textDocument/didOpen",
        json!({"textDocument":{"uri":URI,"version":1,"languageId":"rattle","text":text}}),
    )
    .unwrap()
}

pub fn ready() -> Server {
    let mut s = Server::default();
    request(&mut s, "initialize", json!({"capabilities":{}}));
    notify(&mut s, "initialized", json!({}));
    s
}

pub fn at(text: &str, needle: &str) -> Value {
    let offset = text.find(needle).expect("marker in document");
    let head = &text[..offset];
    json!({"textDocument":{"uri":URI},"position":{"line":head.matches('\n').count(),"character":head.rsplit('\n').next().unwrap().encode_utf16().count()}})
}

pub fn cursor(s: &mut Server, source: &str, method: &str) -> Value {
    let params = at(source, "|");
    open(s, &source.replacen('|', "", 1));
    request(s, method, params)
}

pub fn complete(source: &str) -> Vec<Value> {
    let result = cursor(&mut ready(), source, "textDocument/completion");
    result.as_array().unwrap().to_owned()
}

pub fn labels(items: &[Value]) -> Vec<&str> {
    items.iter().map(|i| i["label"].as_str().unwrap()).collect()
}
