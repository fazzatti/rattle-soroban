//! File-local, proof-only declarations. Defer expression typing until use:
//! the result, storage schema and ordered call responses belong to the method.
use super::*;

pub(super) struct Declaration {
    pub name: Ident,
    parameters: Vec<(Ident, syn::Type)>,
    rules: Vec<Clause>,
}

pub(crate) struct Group {
    pub line: usize,
    pub parameters: Vec<(String, Ty)>,
    pub rules: Vec<Clause>,
}

pub(super) fn clause(input: ParseStream) -> syn::Result<Clause> {
    let keyword = input.parse::<Ident>()?;
    let entries;
    braced!(entries in input);
    if keyword == "rejects" {
        let mut cases = vec![];
        while !entries.is_empty() {
            let test: syn::Expr = entries.parse()?;
            entries.parse::<Token![=>]>()?;
            let error: syn::Expr = entries.parse()?;
            cases.push(syn::parse_quote!((#test, #error)));
            if !entries.is_empty() {
                entries.parse::<Token![,]>()?;
            }
        }
        return Ok((keyword, cases));
    }
    if keyword == "cover"
        && entries.peek(Ident)
        && entries.peek2(Token![:])
        && !entries.peek2(Token![::])
    {
        let label = entries.parse::<Ident>()?;
        entries.parse::<Token![:]>()?;
        let mut condition = entries.parse::<syn::Expr>()?;
        if entries.peek(Token![=>]) {
            entries.parse::<Token![=>]>()?;
            let error = entries.parse::<syn::Expr>()?;
            condition = syn::parse_quote!((#condition, #error));
        }
        if !entries.is_empty() {
            entries.parse::<Token![,]>()?;
        }
        if !entries.is_empty() {
            return Err(entries.error("give each named case its own cover clause"));
        }
        return Ok((keyword, vec![syn::parse_quote!(#label = #condition)]));
    }
    if keyword == "calls" {
        let tokens = labels(entries.parse()?);
        let args = syn::parse::Parser::parse2(
            Punctuated::<syn::Expr, Token![,]>::parse_terminated,
            tokens,
        )?;
        return Ok((keyword, args.into_iter().collect()));
    }
    let args = Punctuated::<syn::Expr, Token![,]>::parse_terminated(&entries)?;
    Ok((keyword, args.into_iter().collect()))
}

// Translate a label at the start of a call declaration to a syn assignment.
// Leave paths (::), arguments, struct fields and ordinary Rust untouched.
// Conditional blocks are the only nested lists that allow call labels.
fn labels(tokens: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    use proc_macro2::{Delimiter, Group, Punct, Spacing, TokenTree as T};
    let mut head = true;
    let mut name = false;
    let mut conditional = false;
    tokens
        .into_iter()
        .map(|tt| {
            let was_name = name;
            name = head && matches!(&tt, T::Ident(_));
            if name {
                conditional = matches!(&tt, T::Ident(id) if id == "if" || id == "for");
            }
            head = matches!(&tt, T::Punct(p) if matches!(p.as_char(), ',' | ';'));
            match tt {
                T::Punct(p) if was_name && p.as_char() == ':' && p.spacing() == Spacing::Alone => {
                    let mut eq = Punct::new('=', Spacing::Alone);
                    eq.set_span(p.span());
                    T::Punct(eq)
                }
                T::Group(g) if conditional && g.delimiter() == Delimiter::Brace => {
                    let mut body = Group::new(Delimiter::Brace, labels(g.stream()));
                    body.set_span(g.span());
                    T::Group(body)
                }
                token => token,
            }
        })
        .collect()
}

impl Parse for Declaration {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        if !attribute(&attrs)?.is_empty() || !input.peek(Ident) {
            return Err(
                input.error("declare conditions at file scope without attributes or visibility")
            );
        }
        input.parse::<Ident>()?; // conditions
        let name = input.parse::<Ident>()?;
        let mut parameters = vec![];
        if input.peek(syn::token::Paren) {
            let args;
            syn::parenthesized!(args in input);
            while !args.is_empty() {
                let id = args.parse::<Ident>()?;
                args.parse::<Token![:]>()?;
                parameters.push((id, args.parse()?));
                if !args.is_empty() {
                    args.parse::<Token![,]>()?;
                }
            }
        }
        let body;
        braced!(body in input);
        if body.is_empty() {
            return Err(syn::Error::new(
                name.span(),
                "a conditions group needs at least one rule",
            ));
        }
        let mut rules = vec![];
        while !body.is_empty() {
            let rule = clause(&body)?;
            rules.push(rule);
        }
        Ok(Self {
            name,
            parameters,
            rules,
        })
    }
}

impl Declaration {
    pub(super) fn check(self, defs: &Defs) -> Res<Group> {
        let line = self.name.span().start().line;
        let mut seen = BTreeSet::new();
        let mut parameters = vec![];
        for (id, ty) in self.parameters {
            let key = id.to_string();
            if !seen.insert(key.clone())
                || defs.storage.contains_key(&key)
                || matches!(
                    key.as_str(),
                    "result"
                        | "old"
                        | "response"
                        | "instance"
                        | "temporary"
                        | "persistent"
                        | "executable_refs"
                        | "env"
                )
            {
                return Err(format!(
                    "line {line}: duplicate or reserved condition parameter {key}"
                ));
            }
            let typed = defs
                .names
                .parse(&ty)
                .and_then(|t| {
                    t.valid(defs)?;
                    Ok(t)
                })
                .map_err(|e| {
                    format!(
                        "line {line}: condition parameter {key} in {}: {e}",
                        self.name
                    )
                })?;
            parameters.push((key, typed));
        }
        let mut frames = BTreeSet::new();
        for (word, entries) in &self.rules {
            if word == "apply" {
                // A built-in expansion terminates here. User-defined groups
                // cannot refer to one another, even through an unused group.
                if !matches!(&entries[..], [syn::Expr::Call(call)] if frontend::path(&call.func)?.starts_with("rattle::proof::"))
                {
                    return Err(format!(
                        "line {line}: apply groups directly on a method, not inside another group"
                    ));
                }
            } else {
                frontend::rule_shape(word, entries, &mut frames)?;
            }
        }
        Ok(Group {
            line,
            parameters,
            rules: self.rules,
        })
    }
}

impl Declaration {
    pub(super) fn resolve(&mut self, scope: &mut modules::Scope) {
        use syn::visit_mut::VisitMut;
        for (_, t) in &mut self.parameters {
            scope.visit_type_mut(t);
        }
        for (_, args) in &mut self.rules {
            for arg in args {
                scope.visit_expr_mut(arg);
            }
        }
    }
}
