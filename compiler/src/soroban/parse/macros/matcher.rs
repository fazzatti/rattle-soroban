//! Each rule is tried left to right on a fresh input. An occurrence
//! in a repetition commits the separator together with its full body.
//! This leaves a trailing comma available to the common $(,)? suffix.
use super::*;
use grammar::{Fragment, Node, Repeat};
use syn::{ext::IdentExt, parse::discouraged::Speculative, Token};

pub(super) type Bindings = BTreeMap<String, Value>;

pub(super) enum Value {
    Single(TokenStream, usize),
    Many(Vec<Value>),
}

impl Value {
    pub fn at(&self, indices: &[usize]) -> &Value {
        let mut value = self;
        for &index in indices {
            if let Self::Many(list) = value {
                value = &list[index];
            }
        }
        value
    }
}

fn exact(input: ParseStream, wanted: &T, scope: &hygiene::Marks) -> syn::Result<()> {
    let got = input.parse::<T>()?;
    let same = match (wanted, &got) {
        (T::Ident(x), T::Ident(y)) => *x == scope.name(y),
        (T::Punct(x), T::Punct(y)) => x.as_char() == y.as_char(),
        (T::Literal(x), T::Literal(y)) => x.to_string() == y.to_string(),
        _ => false,
    };
    if !same {
        return Err(Error::new(got.span(), format!("expected {wanted}")));
    }
    Ok(())
}

// Cut out the original tokens rather than printing the syntax tree back.
// In particular this preserves call-site markers on forwarded captures.
fn fragment(input: ParseStream, kind: Fragment) -> syn::Result<Value> {
    let start = input.cursor();
    // syn's identifier and literal parsers may enter an invisible
    // group. An expression forwarded by a caller is already parsed.
    if start.group(Delimiter::None).is_some()
        && !matches!(kind, Fragment::Expr | Fragment::Expr2021 | Fragment::Tt)
    {
        return Err(input.error("expected an expression capture for this forwarded expression"));
    }
    match kind {
        Fragment::Ident => {
            if input.peek(Token![_]) {
                return Err(input.error("expected a named identifier"));
            }
            Ident::parse_any(input)?;
        }
        Fragment::Tt => {
            token(input)?;
        }
        Fragment::Expr | Fragment::Expr2021 => {
            if matches!(kind, Fragment::Expr2021)
                && (input.peek(Token![const]) || input.peek(Token![_]))
            {
                return Err(input.error("expected a Rust 2021 expression"));
            }
            input.parse::<syn::Expr>()?;
        }
        Fragment::Literal => {
            input.parse::<syn::Lit>()?;
        }
        Fragment::Ty => {
            input.parse::<syn::Type>()?;
        }
        Fragment::Block => {
            input.parse::<syn::Block>()?;
        }
        Fragment::Pat => {
            syn::Pat::parse_multi_with_leading_vert(input)?;
        }
        Fragment::PatParam => {
            syn::Pat::parse_single(input)?;
        }
        Fragment::Path => {
            input.parse::<syn::Path>()?;
        }
        Fragment::Item => {
            input.parse::<syn::Item>()?;
        }
        Fragment::Lifetime => {
            input.parse::<syn::Lifetime>()?;
        }
        Fragment::Meta => {
            input.parse::<syn::Meta>()?;
        }
        Fragment::Vis => {
            input.parse::<syn::Visibility>()?;
        }
        Fragment::Stmt => {
            let look = input.fork();
            // A statement capture excludes the trailing semicolon,
            // except when it is part of an item.
            if input.peek(Token![let]) {
                input.parse::<Token![let]>()?;
                syn::Pat::parse_single(input)?;
                if input.parse::<Option<Token![:]>>()?.is_some() {
                    input.parse::<syn::Type>()?;
                }
                if input.parse::<Option<Token![=]>>()?.is_some() {
                    input.parse::<syn::Expr>()?;
                    if input.parse::<Option<Token![else]>>()?.is_some() {
                        input.parse::<syn::Block>()?;
                    }
                }
            } else if look.parse::<syn::Item>().is_ok() {
                input.advance_to(&look);
            } else {
                input.parse::<syn::Expr>()?;
            }
        }
    }
    let mut output = TokenStream::new();
    let mut cursor = start;
    while cursor != input.cursor() {
        // A path parser can stop partway into an opaque expression.
        // Never split a previously captured fragment.
        let Some((tt, next)) = cursor.token_tree() else {
            return Err(input.error("macro fragment splits a forwarded expression"));
        };
        output.extend([tt]);
        cursor = next;
    }
    if matches!(kind, Fragment::Expr | Fragment::Expr2021) {
        output = TokenStream::from(group(Delimiter::None, start.span(), output));
    }
    let cost = weight(output.clone(), 0)?;
    Ok(Value::Single(output, cost))
}

fn repeated(
    input: ParseStream,
    r: &Repeat,
    scope: &hygiene::Marks,
    bindings: &mut Bindings,
) -> syn::Result<()> {
    let mut rows = Vec::new();
    while !input.is_empty() {
        let look = input.fork();
        if !rows.is_empty() && r.separator.iter().any(|t| exact(&look, t, scope).is_err()) {
            break;
        }
        let mut row = Bindings::new();
        if sequence(&look, &r.body, scope, &mut row).is_err() {
            break;
        }
        // Grammar validation excludes nullable repetition bodies.
        debug_assert!(input.cursor() != look.cursor());
        input.advance_to(&look);
        rows.push(row);
        if r.op == '?' {
            break;
        }
    }
    if rows.is_empty() && r.op == '+' {
        return Err(input.error("expected at least one repetition"));
    }
    for name in &r.names {
        let values = rows
            .iter_mut()
            .map(|row| row.remove(name).unwrap())
            .collect();
        bindings.insert(name.clone(), Value::Many(values));
    }
    Ok(())
}

fn sequence(
    input: ParseStream,
    nodes: &[Node],
    scope: &hygiene::Marks,
    bindings: &mut Bindings,
) -> syn::Result<()> {
    for node in nodes {
        match node {
            Node::Token(token) => exact(input, token, scope)?,
            Node::Group(delim, _, inner) => {
                let g = input.parse::<Group>()?;
                if g.delimiter() != *delim {
                    return Err(input.error("expected a different macro delimiter"));
                }
                (|s: ParseStream| sequence(s, inner, scope, bindings)).parse2(g.stream())?;
            }
            Node::Variable(id, kind) => {
                bindings.insert(id.to_string(), fragment(input, *kind)?);
            }
            Node::Repeat(r) => repeated(input, r, scope, bindings)?,
        }
    }
    Ok(())
}

pub(super) fn capture(
    scope: &hygiene::Marks,
    nodes: &[Node],
    args: TokenStream,
) -> syn::Result<Bindings> {
    (|input: ParseStream| {
        let mut result = Bindings::new();
        sequence(input, nodes, scope, &mut result)?;
        Ok(result)
    })
    .parse2(args)
}
