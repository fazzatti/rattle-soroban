//! SDK clients have a phantom lifetime on the guest. Resolve only aliases
//! whose final owner is a generated client, outside the ABI type table.
use super::*;
use syn::{GenericArgument, GenericParam, ItemType, PathArguments, Type};

pub(super) fn parameter(alias: &ItemType) -> Option<String> {
    let params = &alias.generics.params;
    if params.len() == 1 {
        if let GenericParam::Lifetime(p) = &params[0] {
            if p.attrs.is_empty()
                && p.bounds.is_empty()
                && p.lifetime.ident != "_"
                && p.lifetime.ident != "static"
            {
                return Some(p.lifetime.ident.to_string());
            }
        }
    }
    None
}

// A forward reference can name another alias. Collect the client aliases
// after all contractclient and contract declarations in the module are known.
pub(super) fn resolve(defs: &mut Defs, mut pending: Vec<ItemType>) -> Res<()> {
    pending.retain(|t| t.generics.params.is_empty() || parameter(t).is_some());
    for _ in 0..48 {
        let before = pending.len();
        let mut next = vec![];
        for alias in pending {
            let param = parameter(&alias);
            if let Type::Path(p) = &*alias.ty {
                let lifetime = param.as_deref().unwrap_or("static");
                if p.qself.is_none() {
                    if let Some(owner) = defs.client_owner(&p.path, false, Some(lifetime))? {
                        let id = alias.ident.to_string();
                        defs.names.aliases.remove(&id);
                        defs.client_aliases.insert(id, (owner, param.is_some()));
                        continue;
                    }
                }
            }
            next.push(alias);
        }
        pending = next;
        if pending.len() == before {
            break;
        }
    }
    // An ordinary alias still passes the existing generic validation.
    for t in pending {
        if !t.generics.params.is_empty() {
            generic::validate_alias(&t)?;
        }
    }
    Ok(())
}

impl Defs {
    // Module imports have already been normalized. Never infer an owner
    // from a suffix or an apparent method signature.
    pub(in crate::soroban) fn client_owner(
        &self,
        path: &syn::Path,
        method: bool,
        declared: Option<&str>,
    ) -> Res<Option<String>> {
        let parts = &path.segments;
        let n = parts.len().saturating_sub(usize::from(method));
        let token = n == 2 && parts[0].ident == "token"
            || n == 3 && parts[0].ident == "soroban_sdk" && parts[1].ident == "token";
        if n != 1 && !token {
            return Ok(None);
        }
        let owner = &parts[n - 1];
        let key = owner.ident.to_string();
        let (name, generic) = if !token && self.client_types.contains(&key) {
            (key.clone(), true)
        } else if let Some(alias) = self.client_aliases.get(&key).filter(|_| !token) {
            alias.clone()
        } else if !token && (self.types.contains_key(&key) || self.names.aliases.contains_key(&key))
        {
            return Ok(None);
        } else {
            match key.as_str() {
                "TokenClient" => ("token::TokenClient".into(), true),
                "Client" if token => ("token::TokenClient".into(), true),
                "StellarAssetClient" => ("token".into(), true),
                _ => return Ok(None),
            }
        };
        let valid = match &owner.arguments {
            PathArguments::None => declared.is_none() || !generic && declared == Some("static"),
            PathArguments::AngleBracketed(g) if generic && g.args.len() == 1 => {
                matches!(&g.args[0], GenericArgument::Lifetime(l)
                    if declared.map_or_else(|| l.ident == "_" || l.ident == "static", |id| l.ident == id))
            }
            _ => false,
        };
        if !valid || parts.iter().take(n - 1).any(|p| !p.arguments.is_none()) {
            return Err(format!(
                "invalid lifetime or type arguments for generated client {key}"
            ));
        }
        Ok(Some(name))
    }
}
