//! Compile matchers and output templates once. Variables are unique
//! within an arm. Each enclosing repetition adds a capture dimension,
//! including when the input contains zero occurrences of that pattern.
use super::*;
use std::collections::BTreeSet;
use syn::{ext::IdentExt, parse::Parse, Token};

pub(super) struct Rule {
    pub matcher: Vec<Node>,
    pub output: Vec<Node>,
}

pub(super) struct Repeat {
    pub body: Vec<Node>,
    pub names: BTreeSet<String>,
    pub separator: Vec<T>,
    pub op: char,
    pub span: Span,
}

#[derive(Clone, Copy)]
pub(super) enum Fragment {
    Ident,
    Tt,
    Expr,
    Expr2021,
    Literal,
    Ty,
    Block,
    Pat,
    PatParam,
    Path,
    Item,
    Lifetime,
    Meta,
    Vis,
    Stmt,
}

type Names = BTreeMap<String, Fragment>;

pub(super) enum Node {
    Token(T),
    Group(Delimiter, Span, Vec<Node>),
    Variable(Ident, Fragment),
    Repeat(Repeat),
}

pub(super) struct Rules(pub Vec<Rule>);

impl Parse for Rules {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut rules = Vec::new();
        while !input.is_empty() {
            let left: Group = input.parse()?;
            input.parse::<Token![=>]>()?;
            let right: Group = input.parse()?;
            let mut names = Names::new();
            let matcher = nodes(left.stream(), true, &mut names)?;
            let output = nodes(right.stream(), false, &mut names)?;
            rules.push(Rule { matcher, output });
            if !input.is_empty() {
                input.parse::<Token![;]>()?;
            }
        }
        if rules.is_empty() {
            return Err(input.error("macro_rules! needs at least one rule"));
        }
        Ok(Self(rules))
    }
}

fn names_in(nodes: &[Node], names: &mut BTreeSet<String>) {
    for node in nodes {
        match node {
            Node::Variable(id, _) => {
                names.insert(id.to_string());
            }
            Node::Group(_, _, inner) => names_in(inner, names),
            Node::Repeat(r) => names.extend(r.names.iter().cloned()),
            Node::Token(_) => {}
        }
    }
}

fn nullable(nodes: &[Node]) -> bool {
    nodes.iter().all(|n| match n {
        Node::Variable(_, Fragment::Vis) => true,
        Node::Repeat(r) => r.op != '+',
        _ => false,
    })
}

fn quantifier(input: ParseStream) -> bool {
    input.peek(Token![*]) || input.peek(Token![+]) || input.peek(Token![?])
}

fn repeat(
    input: ParseStream,
    group: Group,
    matcher: bool,
    names: &mut Names,
) -> syn::Result<Repeat> {
    let span = group.span();
    if group.delimiter() != Delimiter::Parenthesis {
        return Err(Error::new(span, "group repeated macro tokens in $(...)"));
    }
    let body = nodes(group.stream(), matcher, names)?;
    if matcher && nullable(&body) {
        return Err(Error::new(span, "a macro repetition must consume input"));
    }
    let mut separator = Vec::new();
    if !quantifier(input) {
        if input.is_empty() || matches!(input.cursor().token_tree(), Some((T::Group(_), _))) {
            return Err(Error::new(span, "expected *, + or ? after the repetition"));
        }
        separator = token(input)?;
    }
    if !quantifier(input) {
        return Err(input.error("expected *, + or ? after the repetition"));
    }
    let op = input.parse::<proc_macro2::Punct>()?.as_char();
    if op == '?' && !separator.is_empty() {
        return Err(Error::new(
            span,
            "an optional repetition cannot have a separator",
        ));
    }
    if matcher
        && op != '?'
        && matches!(
            body.last(),
            Some(Node::Variable(
                _,
                Fragment::Expr | Fragment::Expr2021 | Fragment::Stmt
            ))
        )
    {
        // Without a separator the next occurrence starts directly
        // after this fragment, e.g. $(, $additional:expr)*.
        let valid = if separator.is_empty() {
            match body.as_slice() {
                [Node::Token(a), Node::Token(b), ..] if punct(a, '=') => punct(b, '>'),
                [Node::Token(a), ..] => punct(a, ',') || punct(a, ';'),
                _ => false,
            }
        } else {
            matches!(separator.as_slice(), [t] if punct(t, ',') || punct(t, ';'))
                || matches!(separator.as_slice(), [a,b] if punct(a, '=') && punct(b,'>'))
        };
        if !valid {
            return Err(Error::new(
                span,
                "separate repeated expressions or statements with a comma, semicolon or =>",
            ));
        }
    }
    let mut used = BTreeSet::new();
    names_in(&body, &mut used);
    Ok(Repeat {
        body,
        names: used,
        separator,
        op,
        span,
    })
}

fn leading_separator(input: ParseStream) -> syn::Result<bool> {
    if !(input.peek(Token![$]) && input.peek2(syn::token::Paren)) {
        return Ok(false);
    }
    let look = input.fork();
    look.parse::<Token![$]>()?;
    let body;
    syn::parenthesized!(body in look);
    Ok(body.peek(Token![,]) || body.peek(Token![;]) || body.peek(Token![=>]))
}

fn binding(input: ParseStream, id: Ident, names: &mut Names) -> syn::Result<Node> {
    let name = id.to_string();
    if name == "crate" || names.contains_key(&name) {
        return Err(Error::new(
            id.span(),
            format!("duplicate or reserved macro binding ${name}"),
        ));
    }
    input.parse::<Token![:]>()?;
    let kind = Ident::parse_any(input)?;
    let fragment = match kind.to_string().as_str() {
        "ident" => Fragment::Ident,
        "tt" => Fragment::Tt,
        "expr" => Fragment::Expr,
        "expr_2021" => Fragment::Expr2021,
        "literal" => Fragment::Literal,
        "ty" => Fragment::Ty,
        "block" => Fragment::Block,
        "pat" => Fragment::Pat,
        "pat_param" => Fragment::PatParam,
        "path" => Fragment::Path,
        "item" => Fragment::Item,
        "lifetime" => Fragment::Lifetime,
        "meta" => Fragment::Meta,
        "vis" => Fragment::Vis,
        "stmt" => Fragment::Stmt,
        _ => {
            return Err(Error::new(
                kind.span(),
                format!("unknown macro fragment {kind}"),
            ))
        }
    };
    if matches!(
        fragment,
        Fragment::Expr | Fragment::Expr2021 | Fragment::Stmt
    ) && !input.is_empty()
        && !input.peek(Token![,])
        && !input.peek(Token![;])
        && !input.peek(Token![=>])
        && !leading_separator(input)?
    {
        return Err(
            input.error("follow an expression or statement fragment with a comma, semicolon or =>")
        );
    }
    if !input.is_empty() && !input.peek(Token![,]) && !input.peek(Token![=]) {
        let pattern_boundary = input.peek(Token![if])
            || input.peek(Token![in])
            || (matches!(fragment, Fragment::PatParam) && input.peek(Token![|]));
        if matches!(fragment, Fragment::Pat | Fragment::PatParam) && !pattern_boundary {
            return Err(input.error("invalid token after a pattern fragment"));
        }
        if matches!(fragment, Fragment::Ty | Fragment::Path)
            && !(input.peek(Token![|])
                || input.peek(Token![;])
                || input.peek(Token![:])
                || input.peek(Token![>])
                || input.peek(syn::token::Bracket)
                || input.peek(syn::token::Brace)
                || input.peek(Token![as])
                || input.peek(Token![where])
                || input.peek(Token![$]))
        {
            return Err(input.error("invalid token after a type or path fragment"));
        }
    }
    names.insert(name, fragment);
    Ok(Node::Variable(id, fragment))
}

fn dollar(input: ParseStream, matcher: bool, names: &mut Names) -> syn::Result<Node> {
    input.parse::<Token![$]>()?;
    if matches!(input.cursor().token_tree(), Some((T::Group(_), _))) {
        return Ok(Node::Repeat(repeat(input, input.parse()?, matcher, names)?));
    }
    let id = Ident::parse_any(input)?;
    let name = id.to_string();
    if matcher {
        binding(input, id, names)
    } else if name == "crate" {
        Ok(Node::Token(T::Ident(id)))
    } else if let Some(kind) = names.get(&name) {
        Ok(Node::Variable(id, *kind))
    } else {
        Err(Error::new(
            id.span(),
            format!("unknown macro variable ${name}"),
        ))
    }
}

fn nodes(source: TokenStream, matcher: bool, names: &mut Names) -> syn::Result<Vec<Node>> {
    (|input: ParseStream| {
        let mut output = Vec::new();
        while !input.is_empty() {
            if input.peek(Token![$]) {
                output.push(dollar(input, matcher, names)?);
            } else {
                output.push(match input.parse::<T>()? {
                    T::Group(g) => {
                        Node::Group(g.delimiter(), g.span(), nodes(g.stream(), matcher, names)?)
                    }
                    t => Node::Token(t),
                });
            }
        }
        Ok(output)
    })
    .parse2(source)
}
