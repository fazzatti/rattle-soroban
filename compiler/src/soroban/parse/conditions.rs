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
    let args = Punctuated::<syn::Expr, Token![,]>::parse_terminated(&entries)?;
    Ok((keyword, args.into_iter().collect()))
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
            if rule.0 == "apply" {
                return Err(syn::Error::new(
                    rule.0.span(),
                    "apply groups directly on a method, not inside another group",
                ));
            }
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
            frontend::rule_shape(word, entries, &mut frames)?;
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
