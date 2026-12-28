//! SDK conversion traits are ordinary private guest code. Canonical
//! method selection mirrors the SDK blanket impls in env.rs and env-common's
//! convert.rs. They never give a private Rust type a contract specification.
use super::*;
mod templates;
pub(in crate::soroban) use templates::Template;

pub(in crate::soroban::parse) struct Declaration {
    methods: &'static [&'static str],
    owner: syn::Type,
    parameter: syn::Type,
    error: Option<syn::Type>,
    body: Box<Body>,
}

// Put the explicit method first. FromVal unwraps TryFromVal. IntoVal
// delegates to FromVal. TryIntoVal alone does not provide FromVal.
pub(super) fn methods(name: &Ident) -> Option<&'static [&'static str]> {
    match name.to_string().as_str() {
        "TryFromVal" => Some(&["try_from_val", "try_into_val", "from_val", "into_val"]),
        "TryIntoVal" => Some(&["try_into_val"]),
        "FromVal" => Some(&["from_val", "into_val"]),
        "IntoVal" => Some(&["into_val"]),
        "Borrow" => Some(&["borrow"]),
        _ => None,
    }
}

pub(super) fn parse(
    input: ParseStream,
    scope: &mut modules::Scope,
    name: &Ident,
    methods: &'static [&'static str],
    mut generics: syn::Generics,
) -> syn::Result<Item> {
    use syn::GenericArgument::Type;
    let mut args: syn::AngleBracketedGenericArguments = input.parse()?;
    scope.visit_angle_bracketed_generic_arguments_mut(&mut args);
    scope.check()?;
    let mut args = args.args.into_iter();
    let parameter = if name == "Borrow" {
        let (Some(Type(t)), None) = (args.next(), args.next()) else {
            return Err(input.error("Borrow needs one item type"));
        };
        t
    } else {
        let (Some(Type(syn::Type::Path(env))), Some(Type(parameter)), None) =
            (args.next(), args.next(), args.next())
        else {
            return Err(input.error("an SDK conversion takes <Env, T>"));
        };
        if env.qself.is_some() || !env.path.is_ident("Env") {
            return Err(input.error("the first SDK conversion parameter must be Env"));
        }
        parameter
    };
    input.parse::<Token![for]>()?;
    let owner = scope.ident(input)?;
    let mut segment = syn::PathSegment::from(owner.clone());
    if input.peek(Token![<]) {
        let mut args: syn::AngleBracketedGenericArguments = input.parse()?;
        scope.visit_angle_bracketed_generic_arguments_mut(&mut args);
        args.colon2_token = Some(Default::default());
        segment.arguments = syn::PathArguments::AngleBracketed(args);
    }
    generics.where_clause = input.parse()?;
    scope.visit_generics_mut(&mut generics);
    scope.check()?;
    let block;
    braced!(block in input);
    let method = methods[0];
    let mut error = None;
    let mut body = None;
    while !block.is_empty() {
        let look = block.fork();
        look.call(Attribute::parse_outer)?;
        if look.peek(Token![type]) {
            let mut item: syn::ImplItemType = block.parse()?;
            if error.is_some()
                || item.ident != "Error"
                || !method.starts_with("try_")
                || !item.generics.params.is_empty()
                || item.generics.where_clause.is_some()
                || !attribute(&item.attrs)?.is_empty()
            {
                return Err(block.error("use one type Error = T; for a fallible SDK conversion"));
            }
            scope.visit_type_mut(&mut item.ty);
            scope.check()?;
            error = Some(item.ty);
        } else {
            if body.is_some() || look.peek(Token![pub]) {
                return Err(block.error(format!("expected only a private {method} method")));
            }
            let mut f = function(&block, Some(&owner), false)?;
            if f.sig.ident != method
                || f.sig.constness.is_some()
                || !f.sig.generics.params.is_empty()
                || f.view
                || !f.rules.is_empty()
            {
                return Err(block.error(format!("expected the concrete SDK method {method}")));
            }
            scope.body(&mut f)?;
            body = Some(Box::new(f));
        }
    }
    let mut body = body.ok_or_else(|| block.error(format!("missing SDK method {method}")))?;
    if method.starts_with("try_") {
        let err = error
            .clone()
            .ok_or_else(|| block.error("a fallible SDK conversion needs type Error"))?;
        let mut projections = Projections::default();
        projections.insert(
            "Self",
            &name.to_string(),
            BTreeMap::from([("Error".into(), err)]),
        );
        projections.body(&mut body);
    }
    // A Vec lookup reads the borrowed item immediately. Pass a private
    // snapshot through the same one-word call path as an SDK conversion.
    // The placeholder environment is erased during receiver normalization.
    if method == "borrow" {
        let sig = &mut body.sig;
        let syn::ReturnType::Type(_, ty) = &mut sig.output else {
            return Err(block.error("Borrow needs fn borrow(&self) -> &T"));
        };
        if sig.inputs.len() != 1 {
            return Err(block.error("Borrow takes only a shared receiver"));
        }
        let syn::Type::Reference(view) = ty.as_ref() else {
            return Err(block.error("Borrow must return a shared reference"));
        };
        if view.mutability.is_some() {
            return Err(block.error("Borrow cannot return a mutable reference"));
        }
        *ty = view.elem.clone();
        sig.inputs.push(syn::parse_quote!(_: &Env));
    }
    let mode = receivers::receiver(&mut body.sig).map_err(|message| block.error(message))?;
    let expected = if method == "borrow" || method.ends_with("into_val") {
        receivers::Mode::Shared
    } else {
        receivers::Mode::Static
    };
    if method == "borrow" && mode != expected {
        return Err(block.error("Borrow needs a shared &self receiver"));
    }
    if mode != expected {
        return Err(block.error(format!(
            "use &self for IntoVal and TryIntoVal, or a static {method} for FromVal and TryFromVal"
        )));
    }
    let owner = syn::parse_quote!(#segment);
    let mut replace = receivers::Owner(segment);
    if let Some(t) = &mut error {
        replace.visit_type_mut(t);
    }
    receivers::attach(&mut body, &generics);
    replace.visit_signature_mut(&mut body.sig);
    replace.visit_block_mut(&mut body.block);
    Ok(Item::Conversion(Box::new(Declaration {
        methods,
        owner,
        parameter,
        error,
        body,
    })))
}

// Keep generated names and method emission in source order, even when
// registering the dependencies of a projected error takes several passes.
// No registration occurs until every declared type in its header resolves.
pub(in crate::soroban::parse) fn register_all(
    defs: &mut Defs,
    declarations: impl IntoIterator<Item = Box<Declaration>>,
) -> Res<impl Iterator<Item = Box<Body>>> {
    let mut pending: Vec<_> = declarations.into_iter().enumerate().collect();
    let mut registered = BTreeMap::new();
    while !pending.is_empty() {
        defs.resolve_sdk_aliases(false)?;
        let before = pending.len();
        let mut waiting = vec![];
        let mut reason = None;
        for (i, mut decl) in pending {
            if let Err(e) = decl.resolve_header(defs) {
                reason.get_or_insert(e);
                waiting.push((i, decl));
            } else {
                registered.insert(i, decl.register(defs, i)?);
            }
        }
        if waiting.len() == before {
            return Err(reason.unwrap());
        }
        pending = waiting;
    }
    Ok(registered.into_values())
}

fn shared_type(arg: &syn::PatType) -> Option<&syn::Type> {
    match arg.ty.as_ref() {
        syn::Type::Reference(r) if r.mutability.is_none() => Some(&r.elem),
        _ => None,
    }
}

impl Declaration {
    fn resolve_header(&mut self, defs: &Defs) -> Res<()> {
        if self.body.sig.generics.params.is_empty() {
            for header in [&mut self.owner, &mut self.parameter]
                .into_iter()
                .chain(&mut self.error)
            {
                *header = defs.resolve_sdk_type(header)?;
                defs.names.parse(header)?;
            }
            defs.resolve_sdk_signature(&mut self.body.sig)?;
        }
        Ok(())
    }

    fn register(mut self, defs: &mut Defs, index: usize) -> Res<Box<Body>> {
        let method = self.methods[0];
        let id = format!("__rattle_monoDirectVal{index}");
        if !self.body.sig.generics.params.is_empty() {
            return Template::register(self, defs, id);
        }
        let owner = defs.names.parse(&self.owner)?;
        let param = defs.names.parse(&self.parameter)?;
        let (from, to) = if method == "borrow" || method.ends_with("into_val") {
            (owner, param)
        } else {
            (param, owner)
        };
        let local = |t: &Ty| {
            matches!(
                t,
                Ty::LocalRecord(_) | Ty::LocalEnum(_) | Ty::GenericRecord(_) | Ty::GenericEnum(_)
            )
        };
        if method == "borrow" && (!local(&from) || from == to) {
            return Err("implement Borrow for a local wrapper and a distinct item type".into());
        }
        if !local(&from) && !local(&to) {
            return Err("implement an SDK conversion for a private local struct or enum".into());
        }
        from.valid(defs)?;
        to.valid(defs)?;
        let expected = if let Some(t) = self.error {
            let err = defs.names.parse(&t)?;
            if !err.sdk_conversion_error(defs) {
                return Err("an SDK conversion error must convert into soroban_sdk::Error".into());
            }
            let result = to.clone().outcome(Some(&err), defs);
            defs.conversion_errors.insert(id.clone(), err);
            result
        } else {
            to.clone()
        };
        let sig = &self.body.sig;
        let invalid = || format!("{method} needs &Env, &{from:?} and return type {expected:?}");
        // Receiver normalization places the environment first. Check the
        // two positions themselves, never a filtered list of references.
        let mut inputs = sig.inputs.iter();
        let (Some(syn::FnArg::Typed(env)), Some(syn::FnArg::Typed(arg)), None) =
            (inputs.next(), inputs.next(), inputs.next())
        else {
            return Err(invalid());
        };
        if !matches!(shared_type(env), Some(syn::Type::Path(t)) if t.qself.is_none() && t.path.is_ident("Env"))
            || shared_type(arg)
                .map(|t| defs.names.parse(t))
                .transpose()?
                .as_ref()
                != Some(&from)
            || !matches!(&sig.output, syn::ReturnType::Type(_,t) if defs.names.parse(t)?.local(defs)==expected.clone().local(defs))
        {
            return Err(invalid());
        }
        let pair = defs
            .conversions
            .entry(from.clone())
            .or_default()
            .entry(to.clone())
            .or_default();
        for &selector in self.methods {
            if pair.insert(selector, id.clone()).is_some() {
                return Err(format!(
                    "conflicting SDK conversion {selector} from {from:?} to {to:?}"
                ));
            }
        }
        rename(&mut self.body, &id);
        Ok(self.body)
    }
}

// Direct is reserved for compiler-supplied targets. Source code cannot
// name the generated method and bypass the selected SDK implementation.
fn rename(body: &mut Body, id: &str) {
    let sig = &mut body.sig;
    // Rust permits ignoring a payload while its expression still has
    // effects. Give the lowered argument a fresh, unreferenced binding.
    let mut inputs = sig.inputs.iter_mut();
    let environment = inputs.next().unwrap();
    match inputs.next() {
        Some(syn::FnArg::Typed(arg)) if matches!(&*arg.pat, syn::Pat::Wild(_)) => {
            use quote::ToTokens;
            let reserved = format!(
                "{} {}",
                environment.to_token_stream(),
                body.block.to_token_stream()
            );
            let mut index = 0;
            while reserved.contains(&format!("_sdk_input{index}")) {
                index += 1;
            }
            let name = Ident::new(&format!("_sdk_input{index}"), arg.pat.span());
            *arg.pat = syn::parse_quote!(#name);
        }
        _ => {}
    }

    sig.ident = Ident::new(id, sig.ident.span());
}
