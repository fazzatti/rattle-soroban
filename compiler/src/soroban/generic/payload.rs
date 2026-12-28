//! Keep recursive private layouts finite. A heap edge back to its exact
//! owner carries no nested layout. Only a field projection, constructor or
//! update materializes that edge against the current concrete owner.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::soroban) enum Payload {
    Value(Ty),
    BoxedSelf { optional: bool },
    VectorSelf { optional: bool },
}

fn argument(t: &syn::TypePath) -> Option<&Type> {
    match &t.path.segments.last()?.arguments {
        syn::PathArguments::AngleBracketed(g) if t.qself.is_none() && g.args.len() == 1 => {
            if let Arg::Type(inner) = &g.args[0] {
                return Some(inner);
            }
            None
        }
        _ => None,
    }
}

impl Payload {
    pub fn at(&self, owner: &Ty) -> Ty {
        let (ty, optional) = match self {
            Self::Value(t) => return t.clone(),
            Self::BoxedSelf { optional } => (Ty::Boxed(Box::new(owner.clone())), optional),
            Self::VectorSelf { optional } => (Ty::HeapVec(Box::new(owner.clone())), optional),
        };
        if *optional {
            ty.optional()
        } else {
            ty
        }
    }

    // Indirect Self fields introduce no additional concrete arguments
    // to validate, expand or traverse during cycle detection.
    pub fn value(&self) -> Option<&Ty> {
        match self {
            Self::Value(t) => Some(t),
            _ => None,
        }
    }

    pub fn resolve(
        ty: &Type,
        ident: &syn::Ident,
        generics: &Generics,
        parse: impl FnOnce(&Type) -> Res<Ty>,
    ) -> Res<Self> {
        match Self::indirect(ty, ident, generics) {
            Some(link) => Ok(link),
            None => Ok(Self::Value(parse(ty)?)),
        }
    }

    fn indirect(ty: &Type, ident: &syn::Ident, generics: &Generics) -> Option<Self> {
        let Type::Path(t) = ty else { return None };
        let optional = t.path.segments.len() == 1 && t.path.segments[0].ident == "Option";
        let container = if optional {
            let Type::Path(inner) = argument(t)? else {
                return None;
            };
            inner
        } else {
            t
        };
        let edge = if types::alloc_box(&container.path) {
            Self::BoxedSelf { optional }
        } else if types::alloc_vec(&container.path) {
            Self::VectorSelf { optional }
        } else {
            return None;
        };
        // Compare the normalized declaration before substituting type
        // arguments. A changed or permuted owner is never a self edge.
        let inner = argument(container)?;
        let (_, params, _) = generics.split_for_impl();
        (container.path.segments.len() == 3
            && quote::quote!(#inner).to_string() == quote::quote!(#ident #params).to_string())
        .then_some(edge)
    }
}
