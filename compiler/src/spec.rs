//! Parse a small, non-executable specification language. Its syntax tree goes
//! to the bytecode checker, never to the code generator.
use crate::compiler::{end, number, word};
use rustc_lexer::{tokenize, TokenKind};
use serde::{Deserialize, Serialize};
use syn::parse::{Parse, ParseStream};
use syn::{braced, parenthesized, Ident, LitInt, Result, Token};

// syn expects Rust tokens. Only translate the standalone math operators,
// leaving literals (including raw strings) and comments byte-for-byte intact.
pub fn normalize(src: &str) -> String {
    let mut rest = src;
    let mut normalized = String::with_capacity(src.len());
    for token in tokenize(src) {
        let (text, tail) = rest.split_at(token.len);
        rest = tail;
        normalized.push_str(match (token.kind, text) {
            (TokenKind::Unknown, "≡") => "==",
            (TokenKind::Unknown, "≤") => "<=",
            (TokenKind::Unknown, "≥") => ">=",
            (TokenKind::Unknown, "≠") => "!=",
            _ => text,
        });
    }
    normalized
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Requires,
    Ensures,
    TrapsIf,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Term {
    Literal(u32),
    Name(String),
    Old(String),
}

/// A comparison has the same closed set of meanings in a source clause,
/// a saved manifest and both verifiers.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub enum Comparison {
    #[serde(rename = "==")]
    Eq,
    #[serde(rename = "!=")]
    Ne,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
}

impl TryFrom<String> for Comparison {
    type Error = &'static str;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        match value.as_str() {
            "==" => Ok(Self::Eq),
            "!=" => Ok(Self::Ne),
            "<" => Ok(Self::Lt),
            "<=" => Ok(Self::Le),
            ">" => Ok(Self::Gt),
            ">=" => Ok(Self::Ge),
            _ => Err("unsupported comparison"),
        }
    }
}

impl std::fmt::Display for Comparison {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        })
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Clause {
    pub kind: Kind,
    pub line: usize,
    pub left: Vec<Term>,
    pub op: Comparison,
    pub right: Vec<Term>,
}

fn sum(input: ParseStream, terms: &mut Vec<Term>) -> Result<()> {
    loop {
        if input.peek(LitInt) {
            terms.push(Term::Literal(number(input)?));
        } else if input.peek(syn::token::Paren) {
            let group;
            parenthesized!(group in input);
            sum(&group, terms)?;
            end(&group)?;
        } else {
            let id: Ident = input.parse()?;
            if id == "old" {
                let slot;
                parenthesized!(slot in input);
                let name: Ident = slot.parse()?;
                end(&slot)?;
                terms.push(Term::Old(name.to_string()));
            } else if id == "u32" && input.peek(Token![::]) {
                input.parse::<Token![::]>()?;
                word(input, "MAX")?;
                terms.push(Term::Literal(u32::MAX));
            } else {
                terms.push(Term::Name(id.to_string()));
            }
        }
        if !input.peek(Token![+]) {
            return Ok(());
        }
        input.parse::<Token![+]>()?;
    }
}

impl Parse for Clause {
    fn parse(input: ParseStream) -> Result<Self> {
        let keyword: Ident = input.parse()?;
        let kind = match keyword.to_string().as_str() {
            "requires" => Kind::Requires,
            "ensures" => Kind::Ensures,
            "traps_if" => Kind::TrapsIf,
            _ => {
                return Err(syn::Error::new(
                    keyword.span(),
                    "unknown specification clause",
                ))
            }
        };
        let expr;
        braced!(expr in input);
        let mut left = vec![];
        let mut right = vec![];
        sum(&expr, &mut left)?;
        let op = if expr.peek(Token![==]) {
            expr.parse::<Token![==]>()?;
            Comparison::Eq
        } else if expr.peek(Token![!=]) {
            expr.parse::<Token![!=]>()?;
            Comparison::Ne
        } else if expr.peek(Token![<=]) {
            expr.parse::<Token![<=]>()?;
            Comparison::Le
        } else if expr.peek(Token![>=]) {
            expr.parse::<Token![>=]>()?;
            Comparison::Ge
        } else if expr.peek(Token![<]) {
            expr.parse::<Token![<]>()?;
            Comparison::Lt
        } else if expr.peek(Token![>]) {
            expr.parse::<Token![>]>()?;
            Comparison::Gt
        } else {
            return Err(expr.error("expected a comparison (==, !=, <=, >=, <, >)"));
        };
        sum(&expr, &mut right)?;
        end(&expr)?;
        Ok(Self {
            kind,
            line: keyword.span().start().line,
            left,
            op,
            right,
        })
    }
}

impl Clause {
    pub fn check_names(&self, args: &[String], keys: &[String]) -> std::result::Result<(), String> {
        // With <= 2^32 u32 summands the mathematical sum fits in u64.
        if [&self.left, &self.right]
            .iter()
            .any(|terms| terms.is_empty() || terms.len() as u64 > (1u64 << 32))
        {
            return Err("bad specification sum".into());
        }
        for term in self.left.iter().chain(&self.right) {
            let invalid = match term {
                Term::Literal(_) => continue,
                Term::Name(name) if name == "result" && self.kind == Kind::Ensures => continue,
                Term::Name(name) if args.contains(name) || keys.contains(name) => continue,
                Term::Old(key) if keys.contains(key) && self.kind == Kind::Ensures => continue,
                Term::Old(name) => format!("old({name})"),
                Term::Name(name) => name.clone(),
            };
            return Err(format!(
                "line {}: unknown or misplaced specification name '{invalid}'",
                self.line
            ));
        }
        Ok(())
    }
}

/// Effect declarations are independent of the instructions generated for the body.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads: Option<Located<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modifies: Option<Located<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_auth: Option<Located<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emits: Option<Located<Event>>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Located<T> {
    pub line: usize,
    pub value: T,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub topic: String,
    pub result: bool,
}

impl Effects {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn parse_next(&mut self, input: ParseStream) -> Result<bool> {
        let keyword: Ident = input.fork().parse()?;
        let name = keyword.to_string();
        if !matches!(
            name.as_str(),
            "reads" | "modifies" | "requires_auth" | "emits"
        ) {
            return Ok(false);
        }
        input.parse::<Ident>()?;
        let line = keyword.span().start().line;
        let expr;
        braced!(expr in input);
        match name.as_str() {
            "reads" | "modifies" => {
                let field = if name == "reads" {
                    &mut self.reads
                } else {
                    &mut self.modifies
                };
                if field.is_some() {
                    return Err(syn::Error::new(
                        keyword.span(),
                        format!("duplicate {name} clause"),
                    ));
                }
                let keys = expr.parse_terminated(Ident::parse, Token![,])?;
                let value = keys.into_iter().map(|key| key.to_string()).collect();
                *field = Some(Located { line, value });
            }
            "requires_auth" if self.requires_auth.is_none() => {
                let value = expr.parse::<Ident>()?.to_string();
                self.requires_auth = Some(Located { line, value });
            }
            "emits" if self.emits.is_none() => {
                let topic = expr.parse::<Ident>()?.to_string();
                let result = expr.peek(syn::token::Paren);
                if result {
                    let data;
                    parenthesized!(data in expr);
                    word(&data, "result")?;
                    end(&data)?;
                }
                self.emits = Some(Located {
                    line,
                    value: Event { topic, result },
                });
            }
            _ => {
                return Err(syn::Error::new(
                    keyword.span(),
                    format!("duplicate {name} clause"),
                ))
            }
        }
        end(&expr)?;
        Ok(true)
    }
}
