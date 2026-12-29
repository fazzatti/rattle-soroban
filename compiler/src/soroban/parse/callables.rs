//! Higher-order private helpers are expanded at a concrete call site.
//! Keep callback slots in source order for capture initialization. They
//! are not argument words and never become part of a Wasm signature.
use super::*;
use syn::{GenericParam, PathArguments, Type, TypeParamBound as Bound, WherePredicate};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::soroban) enum Kind {
    Shared,
    Mutable,
    Once,
}

#[derive(Clone)]
pub(in crate::soroban) struct Parameter {
    pub name: String,
    pub kind: Kind,
    pub signature: syn::ParenthesizedGenericArguments,
    pub mutable: bool,
}

#[derive(Default, Clone)]
pub(in crate::soroban) struct Layout {
    pub slots: BTreeMap<usize, Parameter>,
    erased: BTreeSet<usize>,
}

fn callable(bounds: &Punctuated<Bound, Token![+]>) -> Res<Option<Parameter>> {
    for bound in bounds {
        let Bound::Trait(b) = bound else { continue };
        let parts = &b.path.segments;
        let last = parts.last().unwrap();
        let kind = match last.ident.to_string().as_str() {
            "Fn" => Kind::Shared,
            "FnMut" => Kind::Mutable,
            "FnOnce" => Kind::Once,
            _ => continue,
        };
        let ordinary = parts.len() == 1
            || (parts.len() == 3
                && (parts[0].ident == "core" || parts[0].ident == "std")
                && parts[1].ident == "ops");
        if !ordinary
            || bounds.len() != 1
            || b.lifetimes.is_some()
            || !matches!(b.modifier, syn::TraitBoundModifier::None)
        {
            return Err("use one ordinary Fn, FnMut or FnOnce callback bound".into());
        }
        let PathArguments::Parenthesized(signature) = &last.arguments else {
            return Err("declare a callback as Fn(Inputs) -> Output".into());
        };
        return Ok(Some(Parameter {
            name: String::new(),
            kind,
            signature: signature.clone(),
            mutable: false,
        }));
    }
    Ok(None)
}

fn key(t: &Type) -> Option<String> {
    let Type::Path(p) = t else { return None };
    p.path.get_ident().map(ToString::to_string)
}

impl Layout {
    pub fn extract(sig: &mut syn::Signature) -> Res<Self> {
        let mut layout = Self::default();
        let mut bound = BTreeMap::new();
        let error = "use one named argument per callback parameter";
        if let Some(clause) = &mut sig.generics.where_clause {
            let mut keep = Punctuated::new();
            for predicate in std::mem::take(&mut clause.predicates) {
                if let WherePredicate::Type(t) = &predicate {
                    if let Some(spec) = callable(&t.bounds)? {
                        let name = key(&t.bounded_ty).ok_or(error)?;
                        if t.lifetimes.is_some() || bound.insert(name, spec).is_some() {
                            return Err(error.into());
                        }
                        continue;
                    }
                }
                keep.push(predicate);
            }
            clause.predicates = keep;
            if clause.predicates.is_empty() {
                sig.generics.where_clause = None;
            }
        }
        let mut keep = Punctuated::new();
        for (i, p) in std::mem::take(&mut sig.generics.params)
            .into_iter()
            .enumerate()
        {
            if let GenericParam::Type(t) = &p {
                let name = t.ident.to_string();
                if let Some(spec) = callable(&t.bounds)? {
                    if bound.insert(name.clone(), spec).is_some() {
                        return Err(error.into());
                    }
                } else if !t.bounds.is_empty() && bound.contains_key(&name) {
                    return Err(error.into());
                }
                if bound.contains_key(&name) {
                    if t.default.is_some() || !t.attrs.is_empty() || Ty::simple(&name).is_some() {
                        return Err(error.into());
                    }
                    layout.erased.insert(i);
                    continue;
                }
            }
            keep.push(p);
        }
        sig.generics.params = keep;
        if layout.erased.len() != bound.len() {
            return Err(error.into());
        }
        for (i, arg) in sig.inputs.iter_mut().enumerate() {
            let syn::FnArg::Typed(arg) = arg else {
                continue;
            };
            let spec = match &*arg.ty {
                Type::ImplTrait(t) => callable(&t.bounds)?,
                t => key(t).and_then(|id| bound.remove(&id)),
            };
            if let Some(mut spec) = spec {
                let syn::Pat::Ident(p) = &*arg.pat else {
                    return Err(error.into());
                };
                if p.by_ref.is_some() || p.subpat.is_some() {
                    return Err(error.into());
                }
                spec.name = p.ident.to_string();
                spec.mutable = p.mutability.is_some();
                layout.slots.insert(i, spec);
                *arg.ty = syn::parse_quote!(());
            }
        }
        if !bound.is_empty() {
            return Err(error.into());
        }
        Ok(layout)
    }

    // A callback has an anonymous type. Its explicit argument, if
    // written, must be the underscore in apply::<u32, _>(...).
    pub fn arguments(
        &self,
        args: &syn::AngleBracketedGenericArguments,
        first: usize,
    ) -> Res<syn::AngleBracketedGenericArguments> {
        let mut result = args.clone();
        let mut visible = Punctuated::new();
        for (i, arg) in std::mem::take(&mut result.args).into_iter().enumerate() {
            if self.erased.contains(&(first + i)) {
                if !matches!(arg, syn::GenericArgument::Type(Type::Infer(_))) {
                    return Err("use _ for the inferred callback type".into());
                }
            } else {
                visible.push(arg);
            }
        }
        if visible.len() + self.erased.len() != args.args.len() {
            return Err("include _ for each callback type parameter".into());
        }
        result.args = visible;
        Ok(result)
    }
}
