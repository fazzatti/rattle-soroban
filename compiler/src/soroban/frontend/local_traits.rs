//! Resolve a local trait path before normal private call checking. No
//! receiver expression is evaluated for this lookup. Dot syntax shares
//! the per-owner table with inherent methods, so an overlap is rejected
//! when indexing the declarations, independent of the calls that follow.
use super::*;
use parse::receivers::Mode;

impl Scope<'_> {
    pub(super) fn trait_receiver(&self, expr: &E) -> Option<Ty> {
        if let Some(ty) = self.receiver_type(expr) {
            return Some(ty);
        }
        let path = match borrows::strip(expr) {
            E::Reference(r) => return self.trait_receiver(&r.expr),
            E::Path(p) => &p.path,
            E::Struct(s) => &s.path,
            E::Call(c) => {
                let E::Path(f) = c.func.as_ref() else {
                    return None;
                };
                if let Some(sig) = f
                    .path
                    .get_ident()
                    .and_then(|id| self.defs.functions.get(&id.to_string()))
                {
                    return Some(sig.ret.clone());
                }
                &f.path
            }
            _ => return None,
        };
        if path.segments.len() == 2 {
            let first = &path.segments[0];
            let member = path.segments[1].ident.to_string();
            let owner = self.local_type(&syn::parse_quote!(#first)).ok()?;
            let name = owner.data_name()?;
            if self
                .defs
                .enum_layout(&owner)
                .is_some_and(|e| e.cases.contains_key(&member))
            {
                return Some(owner);
            }
            let method = self.defs.inherent.get(&member)?.get(name)?;
            return self
                .defs
                .functions
                .get(&method.key)
                .map(|sig| sig.ret.clone());
        }
        let ty = syn::Type::Path(syn::TypePath {
            qself: None,
            path: path.clone(),
        });
        self.local_type(&ty)
            .ok()
            .filter(|v| v.data_name().is_some())
    }

    pub(super) fn trait_target(
        &self,
        callee: &E,
        receiver: impl FnOnce() -> Option<Ty>,
    ) -> Res<Option<E>> {
        let E::Path(path) = callee else {
            return Ok(None);
        };
        let segments = &path.path.segments;
        if segments.len() != 2 {
            return Ok(None);
        }
        let id = segments[0].ident.to_string();
        // Built-in and private implementations can coexist. Dispatch on
        // the actual receiver in the SDK path rather than assuming the
        // only user-supplied implementation owns a built-in call.
        if self.defs.names.sdk_extensions.contains(&id)
            && matches!(
                id.as_str(),
                "Event"
                    | "ToXdr"
                    | "FromXdr"
                    | "Gen"
                    | "GenRange"
                    | "GenLen"
                    | "Fill"
                    | "Shuffle"
                    | "ToShuffled"
            )
        {
            return Ok(None);
        }
        let Some(owners) = self.defs.names.local_traits.get(&id) else {
            return Ok(None);
        };
        let name = segments[1].ident.to_string();
        let invalid = || format!("expected <Type as {id}>::{name} with a local implementation");
        if !segments[0].arguments.is_none() || !segments[1].arguments.is_none() {
            return Err(invalid());
        }
        let methods = self.defs.inherent.get(&name).ok_or_else(invalid)?;
        let declared = |owner: &str| {
            methods
                .get(owner)
                .filter(|m| m.trait_name.as_deref() == Some(&id))
        };
        let ty = if let Some(q) = &path.qself {
            // The module pass can shorten a qualified trait path to a
            // single identifier. q.position refers to the original path.
            if q.position == 0 || q.as_token.is_none() {
                return Err(invalid());
            }
            let ty = self.local_type(&q.ty)?;
            ty.valid(self.defs)?;
            Some(ty)
        } else {
            let method = owners
                .keys()
                .find_map(|k| declared(k))
                .ok_or_else(invalid)?;
            if method.mode == Mode::Static {
                return Err(invalid());
            }
            match (method.mode, receiver()) {
                (Mode::Boxed, Some(Ty::Boxed(inner))) => Some(*inner),
                (_, ty) => ty,
            }
        };
        if self.defs.names.sdk_extensions.contains(&id)
            && matches!(id.as_str(), "UnwrapOptimized" | "UnwrapInfallible")
            && ty
                .as_ref()
                .and_then(Ty::data_name)
                .is_none_or(|owner| !owners.contains_key(owner))
        {
            return Ok(None);
        }
        let owner = match &ty {
            Some(ty) => ty.data_name().ok_or_else(invalid)?,
            // With one implementation an unknown temporary is safe to
            // try. The concrete callee still validates that argument.
            None if owners.len() == 1 => owners.keys().next().unwrap(),
            None => return Err(invalid()),
        };
        declared(owner).ok_or_else(invalid)?;
        let mut target = path.clone();
        target.qself = None;
        let head = &mut target.path.segments[0];
        head.ident = syn::Ident::new(owner, head.ident.span());
        if let Some(args) = ty.as_ref().and_then(Ty::generic_args) {
            head.arguments = syn::PathArguments::AngleBracketed(generic::arguments(args));
        }
        Ok(Some(E::Path(target)))
    }
}
