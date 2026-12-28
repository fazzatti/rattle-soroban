//! Index inherent methods separately from contract entry points. Both are
//! parsed before resolution so a type may follow its impl in another module.
//! Only #[contractimpl] contributes public names to the contract spec.
use super::*;
use quote::ToTokens;
use syn::visit_mut::{self, VisitMut};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::soroban) enum Mode {
    Static,
    Value,
    Boxed,
    Shared,
    Exclusive,
}

pub(in crate::soroban) struct Method {
    pub key: String,
    pub mode: Mode,
    pub trait_name: Option<String>,
}

pub(in crate::soroban) type Methods = BTreeMap<String, BTreeMap<String, Method>>;

pub(in crate::soroban) const PREFIX: &str = "__rattle_method";

pub(super) struct Owner(pub(super) syn::PathSegment);

impl Owner {
    pub(super) fn declaration(ident: &Ident, generics: &syn::Generics) -> Self {
        let mut head = syn::PathSegment::from(ident.clone());
        if !generics.params.is_empty() {
            let (_, args, _) = generics.split_for_impl();
            head.arguments = syn::PathArguments::AngleBracketed(syn::parse_quote!(#args));
        }
        Self(head)
    }
}

fn kinds(generics: &syn::Generics) -> Vec<String> {
    generics
        .params
        .iter()
        .map(|p| match p {
            syn::GenericParam::Const(n) => n.ty.to_token_stream().to_string(),
            _ => "type".into(),
        })
        .collect()
}

// The impl declares every generic parameter of its owner exactly once.
// Restrict to the declaration's positional shape so lookup has one target
// and needs neither overlapping impls nor trait selection.
pub(super) fn header(
    input: ParseStream,
    params: &mut syn::Generics,
    plain: bool,
) -> syn::Result<Option<Box<syn::AngleBracketedGenericArguments>>> {
    // An SDK impl may declare input lifetimes while its contract type
    // stays concrete. Individual signatures validate those lifetimes.
    if !input.peek(Token![<])
        && (params.params.is_empty() || !plain && params.params.len() == params.lifetimes().count())
    {
        return Ok(None);
    }
    let bad = || input.error("use impl<T> Record<T> for a generic local record");
    if !plain || params.params.is_empty() || !input.peek(Token![<]) {
        return Err(bad());
    }
    let mut args: syn::AngleBracketedGenericArguments = input.parse()?;
    if args.args.len() != params.params.len() || input.peek(Token![for]) {
        return Err(bad());
    }
    for (arg, param) in args.args.iter().zip(&params.params) {
        let ident = match param {
            syn::GenericParam::Type(p) => &p.ident,
            syn::GenericParam::Const(p) => &p.ident,
            syn::GenericParam::Lifetime(_) => return Err(bad()),
        };
        if !matches!(arg,syn::GenericArgument::Type(syn::Type::Path(p)) if p.path.is_ident(ident)) {
            return Err(bad());
        }
    }
    params.where_clause = input.parse()?;
    args.colon2_token = Some(Default::default());
    Ok(Some(Box::new(args)))
}

pub(super) fn attach(body: &mut Body, params: &syn::Generics) {
    // Keep the impl's parameters first. Owner turbofish arguments and
    // method turbofish arguments can then be checked independently.
    let method = std::mem::replace(&mut body.sig.generics, params.clone());
    body.sig.generics.params.extend(method.params);
    if let Some(clause) = method.where_clause {
        body.sig
            .generics
            .make_where_clause()
            .predicates
            .extend(clause.predicates);
    }
}

impl VisitMut for Owner {
    fn visit_path_mut(&mut self, path: &mut syn::Path) {
        if let Some(first) = path.segments.first_mut().filter(|p| p.ident == "Self") {
            *first = self.0.clone();
        }
        visit_mut::visit_path_mut(self, path);
    }

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        if let Ok(mut args) =
            m.parse_body_with(Punctuated::<syn::Expr, Token![,]>::parse_terminated)
        {
            for expr in &mut args {
                self.visit_expr_mut(expr);
            }
            m.tokens = args.into_token_stream();
        }
    }
}

fn explicit_receiver(ty: &syn::Type) -> Option<Mode> {
    let owner = |t: &syn::Type| matches!(t, syn::Type::Path(p) if p.path.is_ident("Self"));
    match ty {
        t if owner(t) => Some(Mode::Value),
        syn::Type::Reference(r) if owner(&r.elem) => Some(if r.mutability.is_some() {
            Mode::Exclusive
        } else {
            Mode::Shared
        }),
        syn::Type::Path(p)
            if p.qself.is_none()
                && types::alloc_box(&p.path)
                && p.path.segments.len() == 3
                && matches!(&p.path.segments[2].arguments, syn::PathArguments::AngleBracketed(g)
                    if g.args.len() == 1 && matches!(&g.args[0], syn::GenericArgument::Type(t) if owner(t))) =>
        {
            Some(Mode::Boxed)
        }
        _ => None,
    }
}

pub(super) fn receiver(sig: &mut syn::Signature) -> Res<Mode> {
    let Some(r) = sig.receiver() else {
        return Ok(Mode::Static);
    };
    let invalid = "use self, mut self, &self, &mut self or self: alloc::boxed::Box<Self> on an inherent method";
    if !r.attrs.is_empty() {
        return Err(invalid.into());
    }
    let (mode, mutability) = match (&r.reference, r.mutability) {
        (None, m) if r.colon_token.is_some() => (explicit_receiver(&r.ty).ok_or(invalid)?, m),
        (None, m) => (Mode::Value, m),
        (Some(_), None) => (Mode::Shared, None),
        (Some(_), Some(_)) => (Mode::Exclusive, None),
    };
    // syn supplies Self, &Self or &mut Self as the inferred type. Owner
    // resolves it along with every other occurrence in the signature.
    sig.inputs[0] = syn::FnArg::Typed(syn::PatType {
        attrs: vec![],
        pat: Box::new(syn::Pat::Ident(syn::PatIdent {
            attrs: vec![],
            by_ref: None,
            mutability,
            ident: Ident::new("self", r.self_token.span),
            subpat: None,
        })),
        colon_token: Default::default(),
        ty: r.ty.clone(),
    });
    // The SDK environment is implicit in the Wasm function. Leave it in
    // the same position as a private function's Env until take_env runs.
    if matches!(sig.inputs.get(1),Some(syn::FnArg::Typed(a)) if contract::environment(&a.ty)) {
        let first = sig.inputs[0].clone();
        sig.inputs[0] = sig.inputs[1].clone();
        sig.inputs[1] = first;
    }
    Ok(mode)
}

fn derived_clone(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("derive")
            && a.parse_args_with(Punctuated::<Ident, Token![,]>::parse_terminated)
                .is_ok_and(|list| list.iter().any(|item| item == "Clone"))
    })
}

pub(super) fn index(items: &mut Vec<Item>, defs: &mut Defs) -> Res<()> {
    let mut data = BTreeSet::new();
    let executable = items
        .iter()
        .any(|i| matches!(i, Item::Function(f) if f.public));
    for item in items.iter_mut() {
        match item {
            Item::SpecOwner(id) => {
                // A unit namespace may also have static methods that
                // supply a client, an argument builder or a raw schema.
                data.insert(id.clone());
            }
            Item::Struct(s)
                if !s.attrs.iter().any(|a| {
                    a.path().is_ident("contract") || a.path().is_ident("contractevent")
                }) =>
            {
                if executable
                    && s.attrs
                        .iter()
                        .all(|a| a.path().is_ident("derive") || is_doc_or_lint(a))
                {
                    if s.fields.is_empty() {
                        return Err("use a nonempty local struct with concrete fields".into());
                    }
                    Owner::declaration(&s.ident, &s.generics).visit_fields_mut(&mut s.fields);
                    if s.generics.params.is_empty() {
                        defs.names.local_records.insert(s.ident.to_string());
                    } else {
                        defs.names.records.insert(s.ident.to_string(), s.clone());
                    }
                } else if !s.generics.params.is_empty() {
                    return Err(
                        "generic records must be local. Use a concrete #[contracttype] for the ABI"
                            .into(),
                    );
                }
                if derived_clone(&s.attrs) {
                    defs.names.record_clones.insert(s.ident.to_string());
                }
                data.insert(s.ident.to_string());
            }
            Item::Enum(e) => {
                if executable
                    && e.attrs.iter().all(|a| {
                        a.path().is_ident("derive")
                            || is_doc_or_lint(a)
                            || a.path().is_ident("repr")
                    })
                {
                    defs.names
                        .local_enums
                        .insert(e.ident.to_string(), enums::template(e)?);
                } else if !e.generics.params.is_empty() {
                    return Err("use a concrete enum for the Soroban ABI".into());
                }
                if derived_clone(&e.attrs) {
                    defs.names.record_clones.insert(e.ident.to_string());
                }
                data.insert(e.ident.to_string());
            }
            Item::Function(f) if f.sig.ident.to_string().starts_with(PREFIX) => {
                return Err(format!("reserved method prefix {PREFIX}"))
            }
            _ => {}
        }
    }
    // Preserve empty marker traits as well as methods. Collect every
    // implementation before validating bounds, so the source order of
    // records, impls and trait definitions is irrelevant.
    for item in items.iter() {
        let Item::Impl(name, Some(header)) = item else {
            continue;
        };
        if let Some(id) = header.trait_name.as_ref().filter(|_| data.contains(name)) {
            if data.contains(id) {
                return Err(format!("duplicate trait and data type {id}"));
            }
            if defs
                .names
                .local_traits
                .entry(id.clone())
                .or_default()
                .insert(name.clone(), header.params.clone())
                .is_some()
            {
                return Err(format!("overlapping impl {id} for {name}"));
            }
            if header.extension {
                defs.names.sdk_extensions.insert(id.clone());
            }
            if !header.types.is_empty() {
                defs.names
                    .associated
                    .insert((id.clone(), name.clone()), header.types.clone());
            }
        }
    }
    for name in &defs.names.record_clones {
        if defs.names.sdk_implementation("Shuffle", name)
            && defs.names.sdk_implementation("ToShuffled", name)
        {
            return Err(format!(
                "conflicting SDK ToShuffled for {name} with Shuffle + Clone"
            ));
        }
    }
    for record in defs.names.records.values() {
        generic::Parameters::in_scope(&record.generics, &defs.names)?;
    }
    for sum in defs.names.local_enums.values() {
        generic::Parameters::in_scope(&sum.generics, &defs.names)?;
    }
    for item in items.iter() {
        let Item::Impl(name, Some(header)) = item else {
            continue;
        };
        generic::Parameters::in_scope(&header.params, &defs.names)?;
        let expected = defs
            .names
            .owner_generics(name)
            .map(kinds)
            .unwrap_or_default();
        if kinds(&header.params) != expected {
            return Err(format!(
                "impl {name} must supply the declared type and const parameters in order"
            ));
        }
    }
    items.retain(|i| !matches!(i,Item::Impl(t,Some(_)) if data.contains(t)));
    let mut next = 0usize;
    for item in items {
        let Item::Function(body) = item else { continue };
        if !body.inherent {
            continue;
        }
        let owner = body.associated.as_ref().unwrap();
        if !data.contains(owner) {
            if body.public {
                return Err(
                    "public contract methods need #[contractimpl] on the impl block".into(),
                );
            }
            continue;
        }
        let mut head = syn::PathSegment::from(Ident::new(owner, body.sig.ident.span()));
        if let Some(args) = body.owner_args.take() {
            head.arguments = syn::PathArguments::AngleBracketed(*args);
        }
        let mut owner_ty = Owner(head);
        let name = body.sig.ident.to_string();
        if defs
            .names
            .local_enums
            .get(owner)
            .is_some_and(|sum| sum.layout.cases.contains_key(&name))
        {
            return Err(format!(
                "method conflicts with enum constructor {owner}::{name}"
            ));
        }
        let mode = receiver(&mut body.sig)?;
        owner_ty.visit_signature_mut(&mut body.sig);
        owner_ty.visit_block_mut(&mut body.block);
        let key = format!("{PREFIX}{next}");
        next += 1;
        // A pub method on a value is callable from other modules. It never
        // becomes a public contract entry merely through its visibility.
        body.public = false;
        body.sig.ident = Ident::new(&key, body.sig.ident.span());
        if defs
            .inherent
            .entry(name.clone())
            .or_default()
            .insert(
                owner.clone(),
                Method {
                    key,
                    mode,
                    trait_name: body.trait_name.take(),
                },
            )
            .is_some()
        {
            return Err(format!("duplicate method {owner}::{name}"));
        }
    }
    Ok(())
}
