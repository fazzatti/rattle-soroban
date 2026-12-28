//! Resolve projections before choosing the private signature's carriers.
//! Use this same pass after instantiation so a caller's type parameter
//! cannot shadow the concrete owner of a handwritten implementation.
use super::*;
use syn::visit::{self, Visit};

fn template<'a, 'b>(
    t: &'a Type,
    names: &'b types::Names,
) -> Option<(&'b syn::ItemType, &'a syn::AngleBracketedGenericArguments)> {
    if let Type::Path(path) = t {
        if path.qself.is_none() && path.path.segments.len() == 1 {
            let segment = &path.path.segments[0];
            if let PathArguments::AngleBracketed(args) = &segment.arguments {
                return Some((names.parameterized.get(&segment.ident.to_string())?, args));
            }
        }
    }
    None
}

// Ordinary generic aliases still belong to Names::parse. Discover only
// definitions containing a projection, including through forwarding aliases.
// Follow each referenced definition at most once even if it is recursive.
pub(super) fn needed(input: &Type, names: &types::Names) -> bool {
    struct Search<'a> {
        names: &'a types::Names,
        pending: Vec<String>,
        qualified: bool,
    }
    impl<'ast> Visit<'ast> for Search<'_> {
        fn visit_type(&mut self, ty: &'ast Type) {
            if let Some((alias, _)) = template(ty, self.names) {
                self.pending.push(alias.ident.to_string());
            }
            visit::visit_type(self, ty);
        }
        fn visit_qself(&mut self, _: &'ast syn::QSelf) {
            self.qualified = true;
        }
    }
    let mut search = Search {
        names,
        pending: vec![],
        qualified: false,
    };
    search.visit_type(input);
    let mut seen = BTreeSet::new();
    while let Some(id) = search.pending.pop() {
        if seen.insert(id.clone()) {
            search.visit_type(&names.parameterized[&id].ty);
        }
    }
    search.qualified
}

impl Resolver<'_> {
    // An associated type can delegate to another projected type. Share
    // the alias budget so recursion across the two forms is bounded too.
    fn expand(&mut self, id: String, ty: &mut Type, value: Type) -> Res<()> {
        if self.remaining == 0 || self.stack.len() >= 48 || self.stack.contains(&id) {
            return Err("recursive or excessively large projected type alias".into());
        }
        self.remaining -= 1;
        self.stack.push(id);
        *ty = value;
        self.visit_type_mut(ty);
        self.stack.pop();
        Ok(())
    }

    pub(super) fn resolve(&mut self, ty: &mut Type) -> Res<()> {
        let names = &self.defs.names;
        if let Some((alias, args)) = template(ty, names).filter(|(a, _)| needed(&a.ty, names)) {
            let id = alias.ident.to_string();
            let value = generic::alias(alias, args, |t| names.parse(t))?;
            return self.expand(id, ty, value);
        } else if let Some(t) = projection(ty, self.defs)? {
            if needed(&t, names) {
                return self.expand(quote::quote!(#ty).to_string(), ty, t);
            }
            *ty = t;
        }
        Ok(())
    }
}

impl Defs {
    pub(in crate::soroban) fn resolve_sdk_type(&self, ty: &Type) -> Res<Type> {
        Ok(normalize(ty, self)?.unwrap_or_else(|| ty.clone()))
    }

    pub(in crate::soroban) fn resolve_sdk_signature(&self, sig: &mut syn::Signature) -> Res<()> {
        for arg in &mut sig.inputs {
            if let syn::FnArg::Typed(arg) = arg {
                if let Some(ty) = normalize(&arg.ty, self)? {
                    *arg.ty = ty;
                }
            }
        }
        if let syn::ReturnType::Type(_, out) = &mut sig.output {
            if let Some(ty) = normalize(out, self)? {
                **out = ty;
            }
        }
        Ok(())
    }

    // A projected owner can itself be an alias declared later. Retry only
    // unresolved projections, bounded by the ordinary alias depth limit.
    // Preserve the actual type error when dependencies stop changing.
    pub(in crate::soroban) fn resolve_sdk_aliases(&mut self, complete: bool) -> Res<()> {
        let mut pending = self
            .names
            .aliases
            .keys()
            .map(|id| (None, id.clone()))
            .collect::<Vec<_>>();
        for (owner, items) in &self.names.associated {
            if self.names.owner_generics(&owner.1).is_none() {
                pending.extend(items.keys().map(|id| (Some(owner.clone()), id.clone())));
            }
        }
        let mut error = None;
        for _ in 0..48 {
            let before = pending.len();
            error = None;
            pending.retain(|(owner, id)| {
                let input = match owner {
                    Some(owner) => &self.names.associated[owner][id],
                    None => &self.names.aliases[id],
                };
                match normalize(input, self) {
                    Ok(Some(ty)) => {
                        if let Some(owner) = owner {
                            self.names
                                .associated
                                .get_mut(owner)
                                .unwrap()
                                .insert(id.clone(), ty);
                        } else {
                            self.names.aliases.insert(id.clone(), ty);
                        }
                        false
                    }
                    Ok(None) => false,
                    Err(err) => {
                        error.get_or_insert(err);
                        true
                    }
                }
            });
            if pending.is_empty() || pending.len() == before {
                break;
            }
        }
        if complete {
            error.map_or(Ok(()), Err)
        } else {
            Ok(())
        }
    }
}
