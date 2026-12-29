//! Local declarative macros run on token trees, before module indexing.
//! An invocation can therefore generate an ordinary item, a signature,
//! a block, an expression or part of a Rattle clause. There is no Cargo
//! invocation, file lookup or procedural macro execution here.
mod grammar;
mod hygiene;
mod matcher;
mod output;

use proc_macro2::{Delimiter, Group, Ident, Span, TokenStream, TokenTree as T};
use std::collections::BTreeMap;
use syn::{
    parse::{ParseStream, Parser},
    Error, Token,
};

// Entering a group inherits earlier definitions. A child can shadow its
// parent's bindings without copying the entire map or leaking changes.
#[derive(Default)]
struct Scope<'a> {
    parent: Option<&'a Scope<'a>>,
    local: BTreeMap<String, Definition>,
}

impl Scope<'_> {
    fn get(&self, key: &str) -> Option<&Definition> {
        self.local.get(key).or_else(|| self.parent?.get(key))
    }
}

struct Definition {
    rules: grammar::Rules,
    position: usize,
}
struct Limits {
    remaining: usize,
    calls: usize,
    matching: usize,
}

impl Limits {
    fn charge(&mut self, n: usize, span: Span) -> syn::Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(n)
            .ok_or_else(|| Error::new(span, "macro expansion exceeds the token budget"))?;
        Ok(())
    }
}

fn group(delim: Delimiter, span: Span, stream: TokenStream) -> T {
    let mut g = Group::new(delim, stream);
    g.set_span(span);
    T::Group(g)
}

fn punct(t: &T, c: char) -> bool {
    matches!(t, T::Punct(p) if p.as_char() == c)
}

// proc_macro2 splits punctuation into trees. A tt fragment (or separator)
// still consumes a complete Rust token, e.g. ::, => or >>=.
fn token(input: ParseStream) -> syn::Result<Vec<T>> {
    let width = if input.peek(Token![...])
        || input.peek(Token![..=])
        || input.peek(Token![<<=])
        || input.peek(Token![>>=])
    {
        3
    } else if input.peek(Token![::])
        || input.peek(Token![=>])
        || input.peek(Token![->])
        || input.peek(Token![==])
        || input.peek(Token![!=])
        || input.peek(Token![<=])
        || input.peek(Token![>=])
        || input.peek(Token![<<])
        || input.peek(Token![>>])
        || input.peek(Token![..])
        || input.peek(Token![&&])
        || input.peek(Token![||])
        || input.peek(Token![+=])
        || input.peek(Token![-=])
        || input.peek(Token![*=])
        || input.peek(Token![/=])
        || input.peek(Token![%=])
        || input.peek(Token![^=])
        || input.peek(Token![&=])
        || input.peek(Token![|=])
        || input.peek(syn::Lifetime)
    {
        2
    } else {
        1
    };
    (0..width).map(|_| input.parse()).collect()
}

fn token_cost(t: &T) -> usize {
    match t {
        T::Literal(l) => 1 + l.to_string().len() / 32,
        T::Ident(i) => 1 + i.to_string().len() / 32,
        _ => 1,
    }
}

fn weight(source: TokenStream, depth: usize) -> syn::Result<usize> {
    let mut size = 0usize;
    for token in source {
        if depth > 48 {
            return Err(Error::new(
                token.span(),
                "macro token trees are too deeply nested",
            ));
        }
        size = size.saturating_add(match token {
            T::Group(g) => 1 + weight(g.stream(), depth + 1)?,
            _ => token_cost(&token),
        });
    }
    Ok(size)
}

// An expanded expression is a single operand at its use site, just like
// an expr captured as a metavariable. Keep simple names bare for places
// and SDK handles, and preserve delimiters where precedence matters.
fn operand(tokens: TokenStream, span: Span) -> TokenStream {
    use syn::Expr::*;
    if matches!(
        syn::parse2::<syn::Expr>(tokens.clone()),
        Ok(Binary(_)
            | Block(_)
            | Match(_)
            | If(_)
            | Loop(_)
            | Struct(_)
            | Cast(_)
            | Range(_)
            | Reference(_)
            | Unary(_)
            | Closure(_)
            | Assign(_)
            | Return(_)
            | Break(_))
    ) {
        TokenStream::from(group(Delimiter::Parenthesis, span, tokens))
    } else {
        tokens
    }
}

struct Expander {
    marks: hygiene::Marks,
    limits: Limits,
}

impl Expander {
    fn invoke(
        &mut self,
        id: &Ident,
        definition: &Definition,
        args: &Group,
    ) -> syn::Result<TokenStream> {
        self.limits.calls = self
            .limits
            .calls
            .checked_sub(1)
            .ok_or_else(|| Error::new(id.span(), "too many local macro invocations"))?;
        let size = 1 + weight(args.stream(), 0)?;
        for rule in &definition.rules.0 {
            self.limits.matching = self
                .limits
                .matching
                .checked_sub(size + rule.matcher.len())
                .ok_or_else(|| Error::new(id.span(), "macro matching exceeds the work budget"))?;
            if let Ok(bindings) = matcher::capture(&self.marks, &rule.matcher, args.stream()) {
                let mark = self.marks.begin(definition.position);
                let mut emit = output::Emit {
                    bindings: &bindings,
                    mark,
                    limits: &mut self.limits,
                    marks: &mut self.marks,
                };
                return emit.transcribe(&rule.output, &mut Vec::new());
            }
        }
        Err(Error::new(
            args.span(),
            format!("no rule matched this call to {}!", self.marks.name(id)),
        ))
    }

    fn walk(
        &mut self,
        source: TokenStream,
        scope: &mut Scope,
        depth: usize,
    ) -> syn::Result<TokenStream> {
        let input = source.into_iter().collect::<Vec<_>>();
        let mut stream = &input[..];
        let mut out = Vec::new();
        while let Some(first) = stream.first() {
            if depth > 40 {
                return Err(Error::new(
                    first.span(),
                    "macro recursion or token nesting exceeds 40 levels",
                ));
            }
            if let [T::Ident(kw), bang, T::Ident(name), T::Group(body), tail @ ..] = stream {
                if punct(bang, '!') && self.marks.name(kw) == "macro_rules" {
                    if self.marks.tagged(kw) {
                        return Err(Error::new(
                            name.span(),
                            "define macro_rules! directly in the source",
                        ));
                    }
                    while let [.., p, T::Group(g)] = &out[..] {
                        if g.delimiter() != Delimiter::Bracket || !punct(p, '#') {
                            break;
                        }
                        let attr = g.stream().into_iter().next();
                        if !matches!(attr, Some(T::Ident(id)) if id == "doc" || id == "allow") {
                            return Err(Error::new(
                                g.span(),
                                "use local macro_rules! without export or configuration attributes",
                            ));
                        }
                        out.truncate(out.len() - 2);
                    }
                    let rules = syn::parse2(body.stream())?;
                    scope.local.insert(
                        name.to_string(),
                        Definition {
                            position: kw.span().byte_range().start,
                            rules,
                        },
                    );
                    stream = tail;
                    if body.delimiter() != Delimiter::Brace {
                        if !stream.first().is_some_and(|t| punct(t, ';')) {
                            return Err(Error::new(
                                body.span(),
                                "terminate macro_rules! with a semicolon",
                            ));
                        }
                        stream = &stream[1..];
                    }
                    continue;
                }
            }
            if let [T::Ident(id), bang, T::Group(args), tail @ ..] = stream {
                let qualified = matches!(&out[..], [.., a, b] if punct(a, ':') && punct(b, ':'));
                if punct(bang, '!') && !qualified {
                    let key = self.marks.name(id);
                    if let Some(rule) = scope.get(&key) {
                        let raw = self.invoke(id, rule, args)?;
                        let expanded = self.walk(raw, scope, depth + 1)?;
                        let mut tokens =
                            operand(expanded, id.span()).into_iter().collect::<Vec<_>>();
                        stream = tail;
                        // Item and statement invocations can supply a
                        // terminating semicolon outside the macro call.
                        let terminated = tokens.is_empty()
                            || tokens.last().is_some_and(|t| punct(t, ';'))
                            || item_start(&tokens);
                        if tail.first().is_some_and(|t| punct(t, ';')) && terminated {
                            stream = &tail[1..];
                        } else if !terminated
                            && args.delimiter() == Delimiter::Brace
                            && starts_statement(tail)
                        {
                            // A brace-delimited invocation can stand
                            // alone before the next statement.
                            tokens.push(T::Punct(proc_macro2::Punct::new(
                                ';',
                                proc_macro2::Spacing::Alone,
                            )));
                        }
                        out.append(&mut tokens);
                        continue;
                    }
                }
                // Alloy's sol! guest syntax isn't Rust. Leave the
                // entire body of this foreign declaration untouched.
                if punct(bang, '!') && self.marks.name(id) == "sol" {
                    out.extend_from_slice(&stream[..3]);
                    stream = tail;
                    continue;
                }
            }
            if let T::Group(g) = first {
                let mut child = Scope {
                    parent: Some(scope),
                    local: BTreeMap::new(),
                };
                let body = self.walk(g.stream(), &mut child, depth + 1)?;
                if g.delimiter() == Delimiter::None {
                    out.extend(operand(body, g.span()));
                } else {
                    out.push(group(g.delimiter(), g.span(), body));
                }
            } else {
                out.push(first.clone());
            }
            stream = &stream[1..];
        }
        Ok(out.into_iter().collect())
    }
}

fn starts_statement(tail: &[T]) -> bool {
    matches!(tail.first(), Some(T::Ident(i)) if i != "else" && i != "as" && i != "in" && i != "where" && i != "if")
}

fn item_start(mut source: &[T]) -> bool {
    while let [a, T::Group(_), tail @ ..] = source {
        if !punct(a, '#') {
            break;
        }
        source = tail;
    }
    matches!(source.first(),Some(T::Ident(id)) if matches!(id.to_string().as_str(),
        "pub"|"fn"|"struct"|"enum"|"impl"|"use"|"mod"|"type"|"trait"|"const"|"static"))
}

fn contains_rules(source: TokenStream) -> bool {
    let mut todo = vec![source];
    while let Some(group) = todo.pop() {
        for t in group {
            match t {
                T::Ident(id) if id == "macro_rules" => return true,
                T::Group(g) => todo.push(g.stream()),
                _ => {}
            }
        }
    }
    false
}

pub(super) fn expand(input: ParseStream) -> syn::Result<Option<(TokenStream, TokenStream)>> {
    if !contains_rules(input.fork().parse()?) {
        return Ok(None);
    }
    let source: TokenStream = input.parse()?;
    let size = weight(source.clone(), 0)?;
    if size > 262144 {
        return Err(Error::new(
            input.span(),
            "source with macros exceeds the token budget",
        ));
    }
    let mut expander = Expander {
        marks: hygiene::Marks::new(&source),
        limits: Limits {
            remaining: 65536,
            calls: 256,
            matching: 1_048_576,
        },
    };
    let tokens = expander.walk(source.clone(), &mut Scope::default(), 0)?;
    Ok(Some((expander.marks.finish(tokens)?, source)))
}
