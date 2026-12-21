use lsp_server::{Message, Notification, Request};
use serde_json::json;
use std::{
    io::{BufReader, Write},
    process::{Command, Stdio},
};

#[test]
fn stdio_server_accepts_jsonrpc_framing_and_exits_on_request() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rattle-soroban-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let initialize = Message::Request(Request::new(
        1.into(),
        "initialize".into(),
        json!({"capabilities":{}}),
    ));
    initialize.write(&mut stdin).unwrap();
    let Some(Message::Response(response)) = Message::read(&mut stdout).unwrap() else {
        panic!("initialize response")
    };
    let result = response.result.unwrap();
    assert_eq!(result["capabilities"]["textDocumentSync"]["change"], 1);
    assert_eq!(result["capabilities"]["positionEncoding"], "utf-16");
    Message::Notification(Notification::new("initialized".into(), json!({})))
        .write(&mut stdin)
        .unwrap();
    let shutdown = Message::Request(Request::new(2.into(), "shutdown".into(), json!(null)));
    shutdown.write(&mut stdin).unwrap();
    let Some(Message::Response(response)) = Message::read(&mut stdout).unwrap() else {
        panic!("shutdown response")
    };
    assert_eq!(response.id, 2.into());
    let exit = Message::Notification(Notification::new("exit".into(), ()));
    exit.write(&mut stdin).unwrap();
    stdin.flush().unwrap();
    assert!(child.wait().unwrap().success());
}
