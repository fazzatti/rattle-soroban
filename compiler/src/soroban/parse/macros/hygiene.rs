//! Rust local macros have mixed-site hygiene. Introduced locals and
//! labels belong to one expansion. Captures retain their incoming
//! context, including across nested invocations. Other names, such as
//! item paths and struct members, go through ordinary module resolution.
use super::*;
use quote::ToTokens;
use syn::{
    parse::discouraged::Speculative,
    punctuated::Punctuated,
    visit_mut::{self, VisitMut},
    Expr, Pat, Token,
};

// The compiler is not a procedural macro, so no rustc syntax contexts
// are available. Carry marks in collision-free private identifiers until
// the Rust block grammar tells us which occurrences denote bindings.
pub(super) struct Marks {
    prefix: String,
    original: BTreeMap<String, (usize, String)>,
    definitions: Vec<usize>,
}

fn ident(name: &str, span: Span) -> Ident {
    if let Some(s) = name.strip_prefix("r#") {
        Ident::new_raw(s, span)
    } else {
        Ident::new(name, span)
    }
}

impl Marks {
    pub fn new(input: &TokenStream) -> Self {
        let text = input.to_string();
        let used = text
            .split("__rm")
            .skip(1)
            .filter_map(|s| s.split_once('_')?.0.parse::<usize>().ok())
            .collect::<std::collections::BTreeSet<_>>();
        let mut serial = 0;
        while used.contains(&serial) {
            serial += 1;
        }
        let prefix = format!("__rm{serial}_");
        Self {
            prefix,
            original: BTreeMap::new(),
            definitions: vec![0],
        }
    }

    pub fn begin(&mut self, position: usize) -> usize {
        self.definitions.push(position);
        self.definitions.len() - 1
    }

    pub fn mark(&mut self, t: T, mark: usize) -> T {
        let T::Ident(id) = &t else { return t };
        if syn::parse2::<Ident>(TokenStream::from(t.clone())).is_err() {
            return t;
        }
        let original = id.to_string();
        let raw = original.starts_with("r#");
        let name = format!(
            "{}{}{}_{}",
            self.prefix,
            mark,
            if raw { "r" } else { "" },
            original.trim_start_matches("r#")
        );
        self.original.insert(name.clone(), (mark, original));
        T::Ident(Ident::new(&name, id.span()))
    }

    fn key(&self, id: &Ident) -> (usize, String) {
        let text = id.to_string();
        self.original.get(&text).cloned().unwrap_or((0, text))
    }

    pub fn name(&self, id: &Ident) -> String {
        self.key(id).1
    }

    pub fn tagged(&self, id: &Ident) -> bool {
        self.original.contains_key(&id.to_string())
    }

    fn contains_mark(&self, tokens: TokenStream) -> bool {
        tokens.into_iter().any(|t| match t {
            T::Ident(id) => self.tagged(&id),
            T::Group(g) => self.contains_mark(g.stream()),
            _ => false,
        })
    }

    fn restore(&self, tokens: TokenStream) -> TokenStream {
        tokens
            .into_iter()
            .map(|t| match t {
                T::Ident(id) if self.tagged(&id) => T::Ident(ident(&self.name(&id), id.span())),
                T::Group(g) => group(g.delimiter(), g.span(), self.restore(g.stream())),
                t => t,
            })
            .collect()
    }

    // Keep the dialect's headers, attributes, and proof clauses as token
    // trees. Only a function body requires lexical alpha conversion.
    fn functions(&self, tokens: TokenStream) -> syn::Result<TokenStream> {
        (|input: ParseStream| {
            let mut result = TokenStream::new();
            while !input.is_empty() {
                if input.peek(Token![fn]) {
                    let look = input.fork();
                    if let Ok(sig) = look.parse::<syn::Signature>() {
                        let mut clauses = TokenStream::new();
                        while !look.is_empty()
                            && !look.peek(Token![;])
                            && !look.peek(syn::token::Brace)
                        {
                            let t = look.parse::<T>()?;
                            let clause = matches!(&t, T::Ident(_));
                            clauses.extend([t]);
                            if clause && look.peek(syn::token::Brace) {
                                clauses.extend([look.parse::<T>()?]);
                            }
                        }
                        if look.peek(syn::token::Brace) {
                            let body = look.parse::<Group>()?;
                            sig.to_tokens(&mut result);
                            result.extend(clauses);
                            if self.contains_mark(body.stream())
                                || self.contains_mark(sig.to_token_stream())
                            {
                                let mut block =
                                    syn::parse2::<syn::Block>(TokenStream::from(T::Group(body)))?;
                                let mut names = Locals::new(self, &sig);
                                names.visit_block_mut(&mut block);
                                if let Some(error) = names.error {
                                    return Err(error);
                                }
                                block.to_tokens(&mut result);
                            } else {
                                result.extend([T::Group(body)]);
                            }
                            input.advance_to(&look);
                            continue;
                        }
                    }
                }
                result.extend([match input.parse::<T>()? {
                    T::Group(g) if g.delimiter() == Delimiter::Brace => {
                        group(g.delimiter(), g.span(), self.functions(g.stream())?)
                    }
                    t => t,
                }]);
            }
            Ok(result)
        })
        .parse2(tokens)
    }

    pub fn finish(self, tokens: TokenStream) -> syn::Result<TokenStream> {
        Ok(self.restore(self.functions(tokens)?))
    }
}

struct Binding {
    mark: usize,
    position: usize,
    name: String,
    fresh: String,
    label: bool,
}

struct Locals<'a> {
    marks: &'a Marks,
    bindings: Vec<Binding>,
    index: usize,
    alternatives: Option<usize>,
    error: Option<Error>,
}

impl<'a> Locals<'a> {
    fn new(marks: &'a Marks, sig: &syn::Signature) -> Self {
        let mut bindings = Vec::new();
        for arg in &sig.inputs {
            if let syn::FnArg::Typed(param) = arg {
                if let Pat::Ident(p) = &*param.pat {
                    let (mark, name) = marks.key(&p.ident);
                    // SDK argument names are part of contractspecv0.
                    bindings.push(Binding {
                        mark,
                        position: p.ident.span().byte_range().start,
                        fresh: name.clone(),
                        name,
                        label: false,
                    });
                }
            }
        }
        Self {
            marks,
            bindings,
            index: 0,
            alternatives: None,
            error: None,
        }
    }

    fn bind(&mut self, id: &mut Ident, label: bool) {
        let (mark, name) = self.marks.key(id);
        // Unit variants and constants can be parsed as PatIdent.
        if !label && name.starts_with(char::is_uppercase) {
            return;
        }
        // The alternatives of an or-pattern bind the same names.
        if let Some(start) = self.alternatives {
            if let Some(prior) = self.bindings[start..]
                .iter()
                .find(|b| b.mark == mark && b.name == name)
            {
                *id = ident(&prior.fresh, id.span());
                return;
            }
        }
        let fresh = if mark != 0
            || self
                .bindings
                .iter()
                .any(|b| b.label == label && b.name == name)
        {
            self.index += 1;
            format!("{}local{}", self.marks.prefix, self.index)
        } else {
            name.clone()
        };
        self.bindings.push(Binding {
            mark,
            position: id.span().byte_range().start,
            name,
            fresh: fresh.clone(),
            label,
        });
        *id = ident(&fresh, id.span());
    }

    fn reference(&mut self, id: &mut Ident, label: bool) {
        let (mark, name) = self.marks.key(id);
        let same = |b: &&Binding| b.name == name && b.label == label;
        let mut bindings = self.bindings.iter().rev().filter(same);
        let definition = self.marks.definitions[mark];
        if let Some(binding) = bindings.clone().find(|b| b.mark == mark).or_else(|| {
            // An unbound literal in a local macro may refer to a
            // binding visible when the macro was originally defined.
            bindings
                .clone()
                .find(|b| b.mark == 0 && b.position < definition)
        }) {
            *id = ident(&binding.fresh, id.span());
        } else if bindings.any(|b| b.fresh == name) {
            self.error = Some(Error::new(
                id.span(),
                format!(
                    "a macro cannot capture {name} at the invocation site. Pass it as an argument"
                ),
            ));
        }
    }
}

impl VisitMut for Locals<'_> {
    fn visit_block_mut(&mut self, b: &mut syn::Block) {
        let base = self.bindings.len();
        visit_mut::visit_block_mut(self, b);
        self.bindings.truncate(base);
    }

    fn visit_local_mut(&mut self, local: &mut syn::Local) {
        // Initializers and let-else failure paths see the previous binding.
        if let Some(init) = &mut local.init {
            self.visit_local_init_mut(init);
        }
        self.visit_pat_mut(&mut local.pat);
    }

    fn visit_pat_ident_mut(&mut self, p: &mut syn::PatIdent) {
        self.bind(&mut p.ident, false);
        visit_mut::visit_pat_ident_mut(self, p);
    }

    fn visit_pat_or_mut(&mut self, pat: &mut syn::PatOr) {
        let previous = self.alternatives;
        self.alternatives.get_or_insert(self.bindings.len());
        visit_mut::visit_pat_or_mut(self, pat);
        self.alternatives = previous;
    }

    fn visit_field_pat_mut(&mut self, p: &mut syn::FieldPat) {
        visit_mut::visit_field_pat_mut(self, p);
        if let (None, Pat::Ident(id)) = (&p.colon_token, &*p.pat) {
            if matches!(&p.member,syn::Member::Named(n) if *n!=id.ident) {
                p.colon_token = Some(Default::default());
            }
        }
    }

    fn visit_field_value_mut(&mut self, f: &mut syn::FieldValue) {
        visit_mut::visit_field_value_mut(self, f);
        if let (None, Expr::Path(p)) = (&f.colon_token, &f.expr) {
            if matches!(&f.member,syn::Member::Named(n) if !p.path.is_ident(n)) {
                f.colon_token = Some(Default::default());
            }
        }
    }

    fn visit_expr_path_mut(&mut self, p: &mut syn::ExprPath) {
        if let Some(id) = p.path.get_ident().cloned() {
            let mut resolved = id;
            self.reference(&mut resolved, false);
            p.path.segments[0].ident = resolved;
        }
    }

    fn visit_arm_mut(&mut self, arm: &mut syn::Arm) {
        let base = self.bindings.len();
        visit_mut::visit_arm_mut(self, arm);
        self.bindings.truncate(base);
    }

    fn visit_label_mut(&mut self, l: &mut syn::Label) {
        self.bind(&mut l.name.ident, true);
    }

    fn visit_expr_mut(&mut self, e: &mut Expr) {
        let base = self.bindings.len();
        match e {
            Expr::Let(l) => {
                self.visit_expr_mut(&mut l.expr);
                self.visit_pat_mut(&mut l.pat);
                return;
            }
            Expr::ForLoop(f) => {
                self.visit_expr_mut(&mut f.expr);
                if let Some(l) = &mut f.label {
                    self.visit_label_mut(l);
                }
                self.visit_pat_mut(&mut f.pat);
                self.visit_block_mut(&mut f.body);
            }
            Expr::If(i) => {
                self.visit_expr_mut(&mut i.cond);
                self.visit_block_mut(&mut i.then_branch);
                self.bindings.truncate(base);
                if let Some((_, otherwise)) = &mut i.else_branch {
                    self.visit_expr_mut(otherwise);
                }
            }
            Expr::Break(b) => {
                if let Some(l) = &mut b.label {
                    self.reference(&mut l.ident, true);
                }
                if let Some(value) = &mut b.expr {
                    self.visit_expr_mut(value);
                }
            }
            Expr::Continue(c) => {
                if let Some(l) = &mut c.label {
                    self.reference(&mut l.ident, true);
                }
            }
            _ => visit_mut::visit_expr_mut(self, e),
        }
        if matches!(
            e,
            Expr::ForLoop(_)
                | Expr::While(_)
                | Expr::Loop(_)
                | Expr::If(_)
                | Expr::Closure(_)
                | Expr::Block(_)
        ) {
            self.bindings.truncate(base);
        }
    }

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        let name = self.marks.name(&m.path.segments.last().unwrap().ident);
        if name == "matches" {
            let parsed = m.parse_body_with(|input: ParseStream| {
                let value = input.parse::<Expr>()?;
                input.parse::<Token![,]>()?;
                let pat = Pat::parse_multi_with_leading_vert(input)?;
                let guard = if input.parse::<Option<Token![if]>>()?.is_some() {
                    Some(input.parse::<Expr>()?)
                } else {
                    None
                };
                input.parse::<Option<Token![,]>>()?;
                Ok((value, pat, guard))
            });
            if let Ok((mut value, mut pat, guard)) = parsed {
                self.visit_expr_mut(&mut value);
                let base = self.bindings.len();
                self.visit_pat_mut(&mut pat);
                let guard = guard.map(|mut test| {
                    self.visit_expr_mut(&mut test);
                    quote::quote!(if #test)
                });
                self.bindings.truncate(base);
                m.tokens = quote::quote!(#value, #pat #guard);
            }
        } else if let Ok(mut args) =
            m.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated)
        {
            for arg in &mut args {
                self.visit_expr_mut(arg);
            }
            m.tokens = args.into_token_stream();
        } else if name == "vec" {
            let body = &m.tokens;
            let Ok(mut repeat) = syn::parse2::<syn::ExprRepeat>(quote::quote!([#body])) else {
                // Preserve invalid input for the ordinary macro diagnostic.
                return;
            };
            self.visit_expr_repeat_mut(&mut repeat);
            let (elem, len) = (repeat.expr, repeat.len);
            m.tokens = quote::quote!(#elem;#len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_named_arguments_seed_the_local_context_and_invalid_vec_tokens_are_preserved() {
        let sig: syn::Signature =
            syn::parse_quote!(fn sample(&self, _:u32, (a,b):(u32,u32), fee:u32));
        let marks = Marks::new(&sig.to_token_stream());
        let mut locals = Locals::new(&marks, &sig);
        assert_eq!(locals.bindings.len(), 1);
        assert_eq!(locals.bindings[0].name, "fee");
        let mut malformed: syn::Macro = syn::parse_quote!(alloc::vec![fee;]);
        let raw = malformed.tokens.to_string();
        locals.visit_macro_mut(&mut malformed);
        assert_eq!(malformed.tokens.to_string(), raw);
        // Other macros can have token grammars unrelated to expressions.
        // Hygiene must not consume, reinterpret or discard those tokens.
        let mut opaque: syn::Macro = syn::parse_quote!(sol! {function quote(uint fee);});
        let raw = opaque.tokens.to_string();
        locals.visit_macro_mut(&mut opaque);
        assert_eq!(opaque.tokens.to_string(), raw);
    }
}
