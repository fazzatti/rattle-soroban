//! A lossless view of the editor buffer. Recovery, navigation and completion
//! must also work between keystrokes when no complete compiler AST exists.
use lsp_types::{Position, Range};
use rustc_lexer::{tokenize, LiteralKind as Lit, TokenKind as Kind};
use std::ops::Range as Span;

pub struct Token {
    pub span: Span<usize>,
    pub kind: Kind,
    pub parent: Option<usize>,
    pub pair: Option<usize>,
}

impl Token {
    pub fn name(&self) -> bool {
        matches!(self.kind, Kind::Ident | Kind::RawIdent)
    }
}

pub struct Source {
    pub text: String,
    pub tokens: Vec<Token>,
    pub comments: Vec<Span<usize>>,
    pub issue: Option<(Span<usize>, String)>,
    lines: Vec<usize>,
    // Byte offsets of non-ASCII characters and cumulative excess UTF-8 bytes.
    wide: Vec<(usize, usize)>,
}

impl Source {
    pub fn new(text: String) -> Self {
        let mut lines = vec![0];
        let mut wide = vec![];
        let mut excess = 0;
        for (pos, ch) in text.char_indices() {
            if ch == '\n' {
                lines.push(pos + 1);
            } else if !ch.is_ascii() {
                excess += ch.len_utf8() - ch.len_utf16();
                wide.push((pos, excess));
            }
        }
        let mut source = Self {
            text,
            tokens: vec![],
            comments: vec![],
            issue: None,
            lines,
            wide,
        };
        source.lex();
        source
    }

    fn lex(&mut self) {
        use Kind::*;
        let mut stack = Vec::new();
        let mut offset = 0;
        let mut expression = 0;
        for raw in tokenize(&self.text) {
            let span = offset..offset + raw.len;
            offset = span.end;
            let index = self.tokens.len();
            match raw.kind {
                Whitespace => continue,
                LineComment | BlockComment { .. } => {
                    if let BlockComment { terminated: false } = raw.kind {
                        self.issue = Some((
                            span.start..span.start + 2,
                            "Unclosed block comment. Expected */.".into(),
                        ));
                    }
                    self.comments.push(span);
                    continue;
                }
                Literal {
                    kind:
                        Lit::Str { terminated: false }
                        | Lit::ByteStr { terminated: false }
                        | Lit::RawStr {
                            terminated: false, ..
                        }
                        | Lit::RawByteStr {
                            terminated: false, ..
                        },
                    ..
                } => {
                    self.issue = Some((
                        span.start..span.start + 1,
                        "Unclosed string literal.".into(),
                    ));
                }
                _ => {}
            }

            // Bound recursive parser input in both native and Wasm servers.
            // Expressions with many consecutive unary or binary operators can
            // exhaust a stack even in the absence of nested delimiters.
            match raw.kind {
                Semi | Comma | OpenBrace | CloseBrace => expression = 0,
                _ => expression += 1,
            }
            if stack.len() > 64 || expression > 512 || index >= 65536 {
                self.issue = Some((
                    span,
                    "Source too complex for live checking. Use the compiler to check this file."
                        .into(),
                ));
                return;
            }
            let mut token = Token {
                span: span.clone(),
                kind: raw.kind,
                parent: stack.last().copied(),
                pair: None,
            };
            match raw.kind {
                OpenBrace | OpenBracket | OpenParen => stack.push(index),
                CloseBrace | CloseBracket | CloseParen => {
                    if let Some(open) = stack.pop() {
                        let expected = closing(self.word(open));
                        if self.text[span.clone()] == *expected {
                            self.tokens[open].pair = Some(index);
                            token.pair = Some(open);
                            token.parent = stack.last().copied();
                        } else if self.issue.is_none() {
                            self.issue =
                                Some((span, format!("Mismatched delimiter. Expected {expected}.")));
                        }
                    } else if self.issue.is_none() {
                        self.issue = Some((span, "Unexpected closing delimiter.".into()));
                    }
                }
                _ => {}
            }
            self.tokens.push(token);
        }
        if let Some(&open) = stack.last().filter(|_| self.issue.is_none()) {
            self.issue = Some((
                self.tokens[open].span.clone(),
                format!("Unclosed delimiter. Expected {}.", closing(self.word(open))),
            ));
        }
    }

    pub fn word(&self, i: usize) -> &str {
        self.tokens
            .get(i)
            .map_or("", |t| &self.text[t.span.clone()])
    }

    pub fn start(&self, i: usize) -> usize {
        self.tokens.get(i).map_or(self.text.len(), |t| t.span.start)
    }

    pub fn end(&self, i: usize) -> usize {
        self.tokens.get(i).map_or(self.text.len(), |t| t.span.end)
    }

    pub fn pair(&self, i: usize) -> Option<usize> {
        self.tokens.get(i)?.pair
    }

    pub fn parent(&self, i: usize) -> Option<usize> {
        self.tokens.get(i)?.parent
    }

    /// Token index immediately to the left of the insertion point.
    pub fn before(&self, byte: usize) -> Option<usize> {
        self.tokens
            .partition_point(|t| t.span.start < byte)
            .checked_sub(1)
    }

    pub fn name_at(&self, byte: usize) -> Option<usize> {
        let i = self.tokens.partition_point(|t| t.span.end < byte);
        let t = self.tokens.get(i)?;
        let tuple =
            i > 0 && self.word(i - 1) == "." && self.word(i).bytes().all(|b| b.is_ascii_digit());
        if (t.name() || tuple) && t.span.start <= byte {
            Some(i)
        } else if t.span.end == byte {
            self.tokens
                .get(i + 1)
                .filter(|t| t.name() && t.span.start == byte)
                .map(|_| i + 1)
        } else {
            None
        }
    }

    pub fn in_trivia(&self, byte: usize) -> bool {
        let i = self.comments.partition_point(|r| r.start < byte);
        if let Some(span) = i.checked_sub(1).map(|j| &self.comments[j]) {
            if byte < span.end || (byte == span.end && self.text[span.clone()].starts_with("//")) {
                return true;
            }
        }
        self.before(byte).is_some_and(|i| {
            matches!(self.tokens[i].kind, Kind::Literal { .. })
                && (byte < self.end(i)
                    || (byte == self.end(i)
                        && self
                            .issue
                            .as_ref()
                            .is_some_and(|(r, _)| r.start == self.start(i))))
        })
    }

    fn utf16(&self, byte: usize) -> usize {
        let n = self.wide.partition_point(|&(pos, _)| pos < byte);
        byte - n.checked_sub(1).map_or(0, |i| self.wide[i].1)
    }

    pub fn position(&self, byte: usize) -> Position {
        let line = self.lines.partition_point(|&start| start <= byte) - 1;
        Position::new(
            line as u32,
            (self.utf16(byte) - self.utf16(self.lines[line])) as u32,
        )
    }

    pub fn range(&self, span: Span<usize>) -> Range {
        Range::new(self.position(span.start), self.position(span.end))
    }

    pub fn line(&self, line: usize) -> Option<Span<usize>> {
        let start = *self.lines.get(line)?;
        let end = self.lines.get(line + 1).copied().unwrap_or(self.text.len());
        Some(start..start + self.text[start..end].trim_end_matches(['\n', '\r']).len())
    }

    pub fn byte(&self, p: Position) -> Option<usize> {
        let line = self.line(p.line as usize)?;
        let mut units = p.character as usize;
        for (i, c) in self.text[line.clone()].char_indices() {
            if units == 0 {
                return Some(line.start + i);
            }
            units = units.checked_sub(c.len_utf16())?;
        }
        (units == 0).then_some(line.end)
    }
}

fn closing(open: &str) -> &'static str {
    match open {
        "{" => "}",
        "[" => "]",
        _ => ")",
    }
}
