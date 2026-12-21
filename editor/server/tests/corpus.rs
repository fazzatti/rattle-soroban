//! Exercise the same request path as hover in a .rt buffer. Lex the inputs
//! independently of the server so its own index cannot hide an omission.
mod support;
use rustc_lexer::{tokenize, TokenKind};
use serde_json::json;
use std::path::{Path, PathBuf};
use support::*;

fn sources(dir: &Path, paths: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let e = entry.unwrap();
        let path = e.path();
        if e.file_type().unwrap().is_dir() {
            if !matches!(
                e.file_name().to_str(),
                Some("out" | "target" | ".stellar" | ".git")
            ) {
                sources(&path, paths);
            }
        } else if path.extension().is_some_and(|ext| ext == "rt") {
            paths.push(path);
        }
    }
}

#[test]
fn every_identifier_in_the_contract_corpus_has_contextual_hover_help() {
    let mut files = vec![];
    for root in [
        "examples",
        "compiler/tests/fixtures",
        "compiler/tests/parity",
    ] {
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(root),
            &mut files,
        );
    }
    files.sort();
    let mut server = ready();
    let mut missing = vec![];
    let mut positions = 0;
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        open(&mut server, &text);
        let mut offset = 0;
        let mut line = 0;
        let mut character = 0;
        for token in tokenize(&text) {
            let value = &text[offset..offset + token.len];
            if matches!(token.kind, TokenKind::Ident | TokenKind::RawIdent) {
                positions += 1;
                let pos = json!({"textDocument":{"uri":URI},"position":{"line":line,"character":character}});
                let result = request(&mut server, "textDocument/hover", pos);
                if result["contents"]["value"]
                    .as_str()
                    .is_none_or(|s| s.is_empty())
                {
                    missing.push(format!(
                        "{}:{}:{} {value}",
                        file.display(),
                        line + 1,
                        character + 1
                    ));
                }
            }
            for c in value.chars() {
                if c == '\n' {
                    line += 1;
                    character = 0;
                } else {
                    character += c.len_utf16();
                }
            }
            offset += token.len;
        }
    }
    eprintln!(
        "Scanned {positions} identifier positions in {} contracts, {} missing",
        files.len(),
        missing.len()
    );
    assert!(files.len() >= 71 && positions >= 28000);
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn every_example_rule_has_one_explanation_owned_by_its_declaration() {
    let mut files = vec![];
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples"),
        &mut files,
    );
    let mut server = ready();
    let mut count = 0;
    let mut missing = vec![];
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(open(&mut server, &text)["diagnostics"], json!([]));
        let data = request(
            &mut server,
            "rattle/specifications",
            json!({"textDocument":{"uri":URI}}),
        );
        let hints = data["hints"].as_array().unwrap();
        let mut owner = None;
        for (line, raw) in text.lines().enumerate() {
            let trimmed = raw.trim_start();
            if trimmed.starts_with("pub fn ") || trimmed.starts_with("conditions ") {
                owner = Some(line);
            }
            let Some((keyword, _)) = trimmed.split_once('{') else {
                continue;
            };
            if !matches!(
                keyword.trim_end(),
                "reads"
                    | "modifies"
                    | "requires"
                    | "ensures"
                    | "traps_if"
                    | "uses"
                    | "requires_auth"
                    | "emits"
                    | "calls"
                    | "authorizes"
                    | "validates"
                    | "apply"
            ) {
                continue;
            }
            let mut matches = hints.iter().filter(|hint| hint["start"] == line);
            if let Some(hint) = matches.next() {
                assert_eq!(
                    hint["header"][0],
                    owner.unwrap(),
                    "{}:{}",
                    path.display(),
                    line + 1
                );
                assert!(matches.next().is_none());
                let message = hint["text"].as_str().unwrap();
                assert!(!message.is_empty() && message.chars().count() <= 110);
                assert!(!message.contains(['\r', '\n']));
            } else {
                missing.push(format!("{}:{}", path.display(), line + 1));
            }
            count += 1;
        }
    }
    assert!(count >= 643, "Only found {count} clauses");
    assert!(
        missing.is_empty(),
        "{} of {count} clauses missing a hint, starting at {}",
        missing.len(),
        missing[0]
    );
}
