//! Remove Rattle clauses for SDK-only test tooling. Keep every executable token.
use proc_macro2::{Delimiter, TokenStream, TokenTree as T};
use std::ops::Range;

fn annotations(tokens: TokenStream, omit: &mut Vec<Range<usize>>) {
    let mut items = tokens.into_iter().peekable();
    let mut signature = false;
    while let Some(token) = items.next() {
        match token {
            T::Punct(p) if p.as_char() == '#' => {
                if matches!(items.peek(),Some(T::Punct(bang)) if bang.as_char()=='!') {
                    items.next();
                }
                if let Some(T::Group(g)) = items.peek() {
                    if matches!(
                        g.stream().into_iter().next(),
                        Some(T::Ident(id)) if matches!(
                            id.to_string().as_str(),
                            "dialect" | "soroban" | "view" | "bounded"
                        )
                    ) {
                        omit.push(p.span().byte_range().start..g.span().byte_range().end);
                        items.next();
                    }
                }
            }
            T::Ident(id) if !signature && (id == "invariant" || id == "conditions") => {
                for item in items.by_ref() {
                    if let T::Group(g) = item {
                        if g.delimiter() == Delimiter::Brace {
                            omit.push(id.span().byte_range().start..g.span().byte_range().end);
                            break;
                        }
                    }
                }
            }
            T::Ident(id) if id == "fn" => signature = true,
            T::Punct(p) if p.as_char() == ';' => signature = false,
            T::Ident(id)
                if signature
                    && matches!(
                        id.to_string().as_str(),
                        "requires"
                            | "ensures"
                            | "traps_if"
                            | "reads"
                            | "modifies"
                            | "emits"
                            | "requires_auth"
                            | "calls"
                            | "uses"
                            | "authorizes"
                            | "validates"
                            | "apply"
                            | "cover"
                            | "rejects"
                            | "renews"
                    ) =>
            {
                if let Some(T::Group(g)) = items.peek() {
                    if g.delimiter() == Delimiter::Brace {
                        omit.push(id.span().byte_range().start..g.span().byte_range().end);
                        items.next();
                    }
                }
            }
            T::Group(g) if g.delimiter() == Delimiter::Brace => {
                signature = false;
                annotations(g.stream(), omit);
            }
            _ => {}
        }
    }
}

pub fn strip(source: String) -> String {
    let mut src: String = source
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("use rattle::proof::"))
        .collect();
    let mut omit = vec![];
    annotations(src.parse().unwrap(), &mut omit);
    for range in omit.into_iter().rev() {
        src.replace_range(range, "");
    }
    src
}
