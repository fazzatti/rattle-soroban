//! Rust ordered collections share the persistent host representation, but
//! never the SDK Map type. Only homogeneous keys with Rust's ordering on
//! their host values can use the host's positional operations directly.
use super::*;
use syn::{GenericArgument, PathArguments};

#[derive(Copy, Clone, PartialEq, Eq)]
pub(in crate::soroban) enum Tree {
    Map,
    Set,
}

impl Tree {
    pub(in crate::soroban) fn path(p: &syn::Path) -> Option<Self> {
        let p = &p.segments;
        if p.len() < 3
            || p[0].ident != "alloc"
            || !p[0].arguments.is_none()
            || p[1].ident != "collections"
            || !p[1].arguments.is_none()
        {
            return None;
        }
        match p[2].ident.to_string().as_str() {
            "BTreeMap" => Some(Self::Map),
            "BTreeSet" => Some(Self::Set),
            _ => None,
        }
    }

    pub(in crate::soroban) fn is(self, ty: &Ty) -> bool {
        matches!(
            (self, ty),
            (Self::Map, Ty::HeapMap(..)) | (Self::Set, Ty::HeapSet(_))
        )
    }

    pub(in crate::soroban) fn resolve(
        self,
        args: &PathArguments,
        mut parse: impl FnMut(&syn::Type) -> Res<Ty>,
    ) -> Res<Ty> {
        if let PathArguments::AngleBracketed(g) = args {
            use GenericArgument::Type;
            let args = g.args.iter().collect::<Vec<_>>();
            match (self, args.as_slice()) {
                (Self::Map, [Type(k), Type(v)]) => {
                    return Ok(Ty::HeapMap(Box::new(parse(k)?), Box::new(parse(v)?)))
                }
                (Self::Set, [Type(k)]) => return Ok(Ty::HeapSet(Box::new(parse(k)?))),
                _ => {}
            }
        }
        Err("expected alloc::collections::BTreeMap<K,V> or BTreeSet<T>".into())
    }
}

impl Ty {
    pub(in crate::soroban) fn tree_key(&self) -> Res<()> {
        match self {
            t if t.primitive() => Ok(()),
            Self::Void
            | Self::Bool
            | Self::Char
            | Self::NonZero(_)
            | Self::Ordering
            | Self::U256
            | Self::I256
            | Self::Timepoint
            | Self::Duration
            | Self::Symbol
            | Self::Address
            | Self::Bytes
            | Self::BytesN(_)
            | Self::String
            | Self::Text(_) => Ok(()),
            Self::Array(t, _) | Self::HeapVec(t) | Self::Vec(t) => t.tree_key(),
            Self::Tuple(items) => items.iter().try_for_each(Self::tree_key),
            _ => Err(format!(
                "no matching Rust Ord and Soroban key order for {self:?}"
            )),
        }
    }

    pub(in crate::soroban) fn tree_parts(&self) -> Option<(&Ty, Option<&Ty>)> {
        match self {
            Self::HeapMap(k, v) => Some((k, Some(v))),
            Self::HeapSet(k) => Some((k, None)),
            _ => None,
        }
    }

    pub(in crate::soroban) fn tree_repr(&self) -> Ty {
        let (key, item) = self.tree_parts().expect("typed local tree");
        Self::Map(
            Box::new(key.clone()),
            Box::new(item.cloned().unwrap_or(Self::Bool)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_paths_keep_their_own_arity_and_do_not_confuse_sdk_maps() {
        let foreign: syn::Path = syn::parse_quote!(alloc::collections::VecDeque<u32>);
        assert!(Tree::path(&foreign).is_none());
        let map: syn::Path = syn::parse_quote!(alloc::collections::BTreeMap);
        let kind = Tree::path(&map).unwrap();
        let parse = |_: &syn::Type| Ok(Ty::U32);
        let typed: syn::Path = syn::parse_quote!(alloc::collections::BTreeMap<u32, u32>);
        let actual = kind.resolve(&typed.segments[2].arguments, parse).unwrap();
        assert_eq!(actual, Ty::HeapMap(Box::new(Ty::U32), Box::new(Ty::U32)));
        let error = kind.resolve(&map.segments[2].arguments, parse).unwrap_err();
        assert!(error.contains("BTreeMap<K,V>"));
        let sdk = Ty::Map(Box::new(Ty::U32), Box::new(Ty::Bool));
        assert!(sdk.tree_parts().is_none());
        assert!(!kind.is(&sdk));
        let arg: syn::Path = syn::parse_quote!(alloc::collections::BTreeSet<u32>);
        let set = Tree::Set
            .resolve(&arg.segments[2].arguments, parse)
            .unwrap();
        assert_eq!(set, Ty::HeapSet(Box::new(Ty::U32)));
        assert!(kind.resolve(&arg.segments[2].arguments, parse).is_err());
        assert!(Tree::Set
            .resolve(&typed.segments[2].arguments, parse)
            .is_err());
        assert_eq!(sdk, set.tree_repr());
        assert!(!kind.is(&set));
        assert!(Tree::Set.is(&set));
    }
}
