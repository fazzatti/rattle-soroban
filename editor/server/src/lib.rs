//! Transport-independent single-file language server for Rattle Soroban.
//! Uses synchronized buffers and an optional SDK index. No workspace discovery or I/O.
mod completion;
mod conditions;
mod diagnostics;
mod generated;
mod imports;
mod infer;
mod intrinsics;
mod language;
mod navigation;
mod patterns;
mod proofs;
mod reference;
mod sdk;
mod sdk_docs;
mod signature;
mod source;
mod structure;
mod symbols;
#[cfg(any(target_arch = "wasm32", test))]
mod wasm;
use structure::Function;
use symbols::Index;

use lsp_server::{ErrorCode, Message, Notification, Request, Response};
use lsp_types::{
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
};
use serde_json::{json, Value};
use source::Source;
use std::collections::HashMap;

struct Document {
    version: i32,
    src: Source,
    functions: Vec<Function>,
    groups: Vec<structure::Group>,
    blocks: Vec<(u32, u32)>,
    hints: conditions::Hints,
    index: Index,
    analysis: rattle_soroban::SourceAnalysis,
}

impl Document {
    // Reuse the checked export set. A private helper, an SDK trait declaration
    // and an incomplete edit must never become separate verification targets.
    fn verification_lenses(&self, uri: &str) -> Value {
        let lenses = self.functions.iter().filter_map(|f| {
            f.body?;
            let token = f.keyword + 1;
            let name = self.src.word(token);
            if !self.analysis.exports.contains(name) {
                return None;
            }
            Some(json!({
                "range": self.src.range(self.src.tokens[token].span.clone()),
                "command": {
                    "title": format!("Verify {name}"),
                    "command": "rattle.verifyFunction",
                    "arguments": [{"uri":uri, "version":self.version, "name":name}]
                }
            }))
        });
        Value::Array(lenses.collect())
    }
}

#[derive(serde::Deserialize)]
enum Query {
    #[serde(rename = "textDocument/completion")]
    Completion,
    #[serde(rename = "textDocument/signatureHelp")]
    SignatureHelp,
    #[serde(rename = "textDocument/documentSymbol")]
    DocumentSymbol,
    #[serde(rename = "textDocument/definition")]
    Definition,
    #[serde(rename = "textDocument/references")]
    References,
    #[serde(rename = "textDocument/hover")]
    Hover,
    #[serde(rename = "textDocument/codeAction")]
    CodeAction,
    #[serde(rename = "textDocument/codeLens")]
    CodeLens,
    #[serde(rename = "textDocument/foldingRange")]
    FoldingRange,
    #[serde(rename = "rattle/specifications")]
    Specifications,
}

#[derive(Default)]
pub struct Server {
    documents: HashMap<String, Document>,
    sdk_locations: serde_json::Map<String, Value>,
    initialized: bool,
    shutdown: bool,
}

impl Server {
    pub fn handle(&mut self, message: Message) -> Option<Message> {
        match message {
            Message::Request(req) => Some(Message::Response(self.respond(req))),
            Message::Notification(n) if self.initialized && !self.shutdown => {
                self.notify(n).map(Message::Notification)
            }
            _ => None,
        }
    }

    fn respond(&mut self, req: Request) -> Response {
        let id = req.id;
        if req.method == "initialize" && !self.initialized {
            self.initialized = true;
            if let Some(locations) = req
                .params
                .pointer("/initializationOptions/sdkLocations")
                .and_then(Value::as_object)
            {
                self.sdk_locations = locations.clone();
            }
            return Response::new_ok(
                id,
                json!({
                    "serverInfo":{"name":"rattle-soroban-lsp","version":env!("CARGO_PKG_VERSION")},
                    "capabilities":{
                        "positionEncoding":"utf-16",
                        "codeLensProvider":{"resolveProvider":false},
                        "codeActionProvider":{"codeActionKinds":["refactor.rewrite"]},
                        "foldingRangeProvider":true,
                        "documentSymbolProvider":true,
                        "definitionProvider":true,
                        "referencesProvider":true,
                        "hoverProvider":true,
                        "completionProvider":{"triggerCharacters":[".",":","[","{"],
                            "completionItem":{"labelDetailsSupport":true}},
                        "signatureHelpProvider":{"triggerCharacters":["(",",","["]},
                        "textDocumentSync":{"openClose":true,"change":1}
                    }
                }),
            );
        }
        if !self.initialized {
            return Response::new_err(
                id,
                ErrorCode::ServerNotInitialized as i32,
                "Initialize the server first.".into(),
            );
        }
        if self.shutdown || req.method == "initialize" {
            return Response::new_err(
                id,
                ErrorCode::InvalidRequest as i32,
                "Invalid request for this server state.".into(),
            );
        }
        if req.method == "shutdown" {
            self.documents.clear();
            self.shutdown = true;
            return Response::new_ok(id, Value::Null);
        }
        let Ok(query) = serde_json::from_value::<Query>(Value::String(req.method.clone())) else {
            return Response::new_err(
                id,
                ErrorCode::MethodNotFound as i32,
                format!("Unknown method {}", req.method),
            );
        };
        let Some(uri) = req
            .params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
        else {
            return Response::new_err(
                id,
                ErrorCode::InvalidParams as i32,
                "Expected a text document.".into(),
            );
        };
        let Some(doc) = self.documents.get(uri) else {
            return Response::new_ok(id, Value::Null);
        };
        let byte = req
            .params
            .get("position")
            .and_then(|p| serde_json::from_value(p.clone()).ok())
            .and_then(|p| doc.src.byte(p));
        let name = byte.and_then(|b| doc.src.name_at(b));
        let result = match query {
            Query::Completion => json!(byte.map(|b| doc.complete(b))),
            Query::SignatureHelp => json!(byte.and_then(|b| doc.signature(b))),
            Query::DocumentSymbol => json!(doc.index.outline(&doc.src)),
            Query::Definition => {
                json!(name.and_then(|i| doc.definition(i, uri, &self.sdk_locations)))
            }
            Query::References => json!(name.map(|i| doc.references(
                i,
                uri,
                req.params.pointer("/context/includeDeclaration") == Some(&Value::Bool(true))
            ))),
            Query::Hover => json!(name.and_then(|i| doc.hover(i))),
            Query::CodeAction => req
                .params
                .pointer("/range/start")
                .and_then(|p| serde_json::from_value(p.clone()).ok())
                .and_then(|p| doc.src.byte(p))
                .map_or_else(|| json!([]), |at| doc.proof_actions(uri, at)),
            Query::CodeLens => doc.verification_lenses(uri),
            Query::FoldingRange => json!(structure::folds(&doc.src, &doc.blocks)),
            Query::Specifications => {
                json!({"version":doc.version,"lines":doc.blocks.iter().map(|b| b.0).collect::<Vec<_>>(),
                    "blocks":doc.blocks, "hints":doc.hints.values().filter(|hint| hint.inline).collect::<Vec<_>>()})
            }
        };
        Response::new_ok(id, result)
    }

    fn notify(&mut self, n: Notification) -> Option<Notification> {
        match n.method.as_str() {
            "textDocument/didOpen" => {
                let params: DidOpenTextDocumentParams = serde_json::from_value(n.params).ok()?;
                let doc = params.text_document;
                if doc.language_id != "rattle" {
                    return None;
                }
                Some(self.update(doc.uri.as_str(), doc.version, doc.text))
            }
            "textDocument/didChange" => {
                let mut params: DidChangeTextDocumentParams =
                    serde_json::from_value(n.params).ok()?;
                let uri = params.text_document.uri.as_str();
                let version = params.text_document.version;
                if self.documents.get(uri)?.version >= version {
                    return None;
                }
                let change = params.content_changes.pop()?;
                if change.range.is_some() {
                    return None;
                }
                Some(self.update(uri, version, change.text))
            }
            "textDocument/didClose" => {
                let params: DidCloseTextDocumentParams = serde_json::from_value(n.params).ok()?;
                let uri = params.text_document.uri.as_str();
                self.documents.remove(uri)?;
                Some(Notification::new(
                    "textDocument/publishDiagnostics".into(),
                    json!({"uri":uri,"diagnostics":[]}),
                ))
            }
            _ => None,
        }
    }

    fn update(&mut self, uri: &str, version: i32, text: String) -> Notification {
        let src = if text.len() > 512 * 1024 {
            let mut empty = Source::new(String::new());
            empty.issue = Some((
                0..0,
                "Live checking is limited to files up to 512 KiB.".into(),
            ));
            empty
        } else {
            Source::new(text)
        };
        let (errors, analysis) = diagnostics::check(&src);
        let functions = structure::functions(&src);
        let groups = structure::groups(&src);
        let index = Index::new(&src, &functions, &groups);
        let blocks = structure::blocks(&src, &functions, &groups);
        let hints = conditions::hints(&src, &functions, &groups, errors.is_empty());
        self.documents.insert(
            uri.into(),
            Document {
                version,
                src,
                functions,
                groups,
                blocks,
                hints,
                index,
                analysis,
            },
        );
        Notification::new(
            "textDocument/publishDiagnostics".into(),
            json!({"uri":uri,"version":version,"diagnostics":errors}),
        )
    }
}
