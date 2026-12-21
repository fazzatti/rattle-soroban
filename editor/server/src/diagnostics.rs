//! Translate the front end's first error into a single editor diagnostic.
//! No code generation, file access, proof, or fallback to another executable.
use crate::source::Source;
use lsp_types::{Diagnostic, DiagnosticSeverity};
use rattle_soroban::SourceAnalysis;
use std::ops::Range;

pub fn check(src: &Source) -> (Vec<Diagnostic>, SourceAnalysis) {
    if src.issue.is_none() && src.tokens.is_empty() {
        return Default::default();
    }
    let (span, message) = if let Some(issue) = &src.issue {
        issue.clone()
    } else {
        let result = rattle_soroban::analyze_source(&src.text);
        // The compiler's proc-macro2 locations are thread-local. All syntax
        // trees have been dropped. Do not retain old buffers across edits.
        proc_macro2::extra::invalidate_current_thread_spans();
        match result {
            Ok(analysis) => return (vec![], analysis),
            Err(message) => locate(src, &message),
        }
    };
    (
        vec![Diagnostic {
            range: src.range(span),
            severity: Some(DiagnosticSeverity::ERROR),
            source: Some("Rattle".to_owned()),
            message,
            ..Default::default()
        }],
        SourceAnalysis::default(),
    )
}

fn locate(src: &Source, raw: &str) -> (Range<usize>, String) {
    let first = raw.lines().next().unwrap_or(raw);
    let mut message = first;
    let mut line = None;
    let mut column = None;
    if let Some((left, rest)) = first
        .strip_prefix("Line ")
        .and_then(|s| s.split_once(", column "))
    {
        line = left.parse::<usize>().ok();
        if let Some((n, msg)) = rest.split_once(' ') {
            column = n.parse::<usize>().ok();
            message = msg.trim_start();
        }
    } else if let Some((n, msg)) = first
        .split_once("line ")
        .and_then(|(_, s)| s.split_once(": "))
    {
        line = n.parse::<usize>().ok();
        if line.is_some() {
            message = msg;
        }
    }
    let row = line.and_then(|n| src.line(n.saturating_sub(1)));
    let bounds = row.clone().unwrap_or(0..src.text.len());
    let start = src.tokens.partition_point(|t| t.span.start < bounds.start);
    let end = src.tokens.partition_point(|t| t.span.start < bounds.end);
    if let Some(column) = column {
        // syn counts characters in the normalized text. Each mathematical
        // comparison outside a comment or literal expands to two characters.
        let mut remaining = column.saturating_sub(1);
        let mut byte = bounds.end;
        for (pos, c) in src.text[bounds.clone()].char_indices() {
            let pos = pos + bounds.start;
            if remaining == 0 {
                byte = pos;
                break;
            }
            remaining -= 1;
            if matches!(c, '≡' | '≤' | '≥' | '≠') && !src.in_trivia(pos) {
                remaining = remaining.saturating_sub(1);
            }
        }
        if let Some(token) = src.tokens[start..end].iter().find(|t| t.span.end > byte) {
            return (token.span.clone(), message.into());
        }
        return (byte..byte, message.into());
    }
    // Some type errors carry a line and the offending identifier. Prefer
    // the actual word over underlining an entire function or line.
    if let Some((_, detail)) = message.split_once("unknown ") {
        let name = detail
            .split('\'')
            .nth(1)
            .or_else(|| detail.strip_prefix("Soroban type "))
            .or_else(|| detail.split_whitespace().nth(1));
        if let Some(id) = name.and_then(|name| (start..end).find(|&i| src.word(i) == name)) {
            return (src.tokens[id].span.clone(), message.into());
        }
    }
    let span = match row {
        None => src.tokens[0].span.clone(),
        Some(r) => {
            let content = &src.text[r.clone()];
            let left = r.start + content.len() - content.trim_start().len();
            left..left + content.trim().len()
        }
    };
    (span, message.into())
}
