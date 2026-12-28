//! Evaluate T::Item only after a concrete T is known. Its implementation
//! may use different generic names or const arguments from the caller.
//! Bounds on the implementation are checked by Parameters::complete.
use super::*;

impl Parameters {
    pub(super) fn unresolved(&self, ty: &Type) -> bool {
        use syn::visit::{self, Visit};
        struct Pending<'a>(&'a Parameters, bool);
        impl<'ast> Visit<'ast> for Pending<'_> {
            fn visit_path(&mut self, path: &'ast syn::Path) {
                let name = path.segments[0].ident.to_string();
                if self.0.kinds.contains_key(&name) && !self.0.values.contains_key(&name) {
                    self.1 = true;
                } else {
                    visit::visit_path(self, path);
                }
            }
        }
        let mut visitor = Pending(self, false);
        visitor.visit_type(ty);
        visitor.1
    }

    pub(super) fn associated_bounds(
        &mut self,
        owner: &str,
        id: &str,
        args: &syn::PathArguments,
    ) -> Res<()> {
        let invalid = || format!("use {id} or {id}<Item = Type> as a local bound");
        match args {
            syn::PathArguments::None => Ok(()),
            syn::PathArguments::AngleBracketed(g) if !g.args.is_empty() => {
                for arg in &g.args {
                    let Arg::AssocType(ty) = arg else {
                        return Err(invalid());
                    };
                    let key = (owner.to_owned(), id.to_owned(), ty.ident.to_string());
                    if ty.generics.is_some() || self.associated.insert(key, ty.ty.clone()).is_some()
                    {
                        return Err(invalid());
                    }
                }
                Ok(())
            }
            _ => Err(invalid()),
        }
    }

    fn associated_types(
        &self,
        owner: &str,
        id: &str,
        names: &types::Names,
    ) -> Res<BTreeMap<String, Type>> {
        let Some(Binding::Type(ty)) = self.values.get(owner) else {
            return Ok(BTreeMap::new());
        };
        Self::implementation_types(ty, id, names, None)
    }

    // A concrete projection outside a generic call has no enclosing
    // Parameters::complete to check the implementation's own bounds.
    // Substitute the owner's arguments in declaration order in both paths.
    pub(in crate::soroban) fn implementation_types(
        ty: &Ty,
        id: &str,
        names: &types::Names,
        concrete: Option<&Defs>,
    ) -> Res<BTreeMap<String, Type>> {
        if let Some((member, t)) = sdk::item(ty, id, names) {
            if let Some(defs) = concrete {
                sdk::check(ty, id, defs)?;
            }
            return Ok(BTreeMap::from([(member.to_owned(), t)]));
        }
        let Some(record) = ty.data_name() else {
            return Ok(BTreeMap::new());
        };
        let Some(aliases) = names.associated.get(&(id.to_owned(), record.to_owned())) else {
            return Ok(BTreeMap::new());
        };
        let mut aliases = aliases.clone();
        if let Some(arguments) = ty.generic_args() {
            let mut params = Self::in_scope(&names.local_traits[id][record], names)?;
            params.prefix(arguments)?;
            let mut replacement = if let Some(defs) = concrete {
                params.complete(defs)?;
                Substitution(&params.values, params.projections(names)?)
            } else {
                params.substitution()
            };
            for value in aliases.values_mut() {
                replacement.visit_type_mut(value);
            }
        }
        Ok(aliases)
    }

    pub(super) fn projections(&self, names: &types::Names) -> Res<parse::Projections> {
        let mut projected = parse::Projections::default();
        for (name, traits) in &self.local {
            for id in traits {
                projected.insert(name, id, self.associated_types(name, id, names)?);
            }
        }
        self.codec_projections(&mut projected);
        Ok(projected)
    }

    pub(super) fn check_associated(&self, defs: &Defs) -> Res<()> {
        for ((owner, id, item), expected) in &self.associated {
            let aliases = self.associated_types(owner, id, &defs.names)?;
            let actual = aliases
                .get(item)
                .ok_or_else(|| format!("unknown associated type {id}::{item}"))?;
            let actual = defs.names.parse(&defs.resolve_sdk_type(actual)?)?;
            let mut expected = expected.clone();
            Substitution(&self.values, self.projections(&defs.names)?)
                .visit_type_mut(&mut expected);
            let expected = defs.names.parse(&defs.resolve_sdk_type(&expected)?)?;
            if actual != expected {
                return Err(format!(
                    "{owner} requires {id}::{item} = {expected:?}, found {actual:?}"
                ));
            }
        }
        Ok(())
    }
}
