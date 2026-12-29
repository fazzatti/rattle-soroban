//! Resolve the SDK trait call at its position in the adapter chain. Type
//! arguments constrain the actual Result before any later map or filter.
use super::*;
use syn::{GenericArgument, PathArguments, Type};

enum Call<'a> {
    Dot(&'a MethodCall),
    Trait(&'a syn::ExprPath, Box<MethodCall>),
}

pub(super) struct Adapter<'a> {
    call: Call<'a>,
    declaration: Option<&'a PathArguments>,
}

impl std::ops::Deref for Adapter<'_> {
    type Target = MethodCall;
    fn deref(&self) -> &Self::Target {
        match &self.call {
            Call::Dot(m) => m,
            Call::Trait(_, m) => m,
        }
    }
}

impl<'a> Adapter<'a> {
    pub(super) fn method(m: &'a MethodCall) -> Self {
        Self {
            call: Call::Dot(m),
            declaration: None,
        }
    }

    pub(super) fn qualified(scope: &Scope<'_>, call: &'a syn::ExprCall) -> Option<(Self, &'a E)> {
        let E::Path(path) = strip_parens(&call.func) else {
            return None;
        };
        let parts = &path.path.segments;
        if parts.len() != 2
            || parts[0].ident != "UnwrappedEnumerable"
            || parts[1].ident != "unwrapped"
            || scope
                .defs
                .names
                .local_traits
                .contains_key("UnwrappedEnumerable")
            || scope.defs.types.contains_key("UnwrappedEnumerable")
            || call.args.len() != 1
        {
            return None;
        }
        // Only the adapter's name and arguments are used by the traversal.
        // The input remains borrowed in Pipeline, so effects run just once.
        let method = Box::new(syn::parse_quote!(source.unwrapped()));
        Some((
            Self {
                call: Call::Trait(path, method),
                declaration: None,
            },
            &call.args[0],
        ))
    }

    pub(super) fn checked(&self, scope: &Scope<'_>, walk: &Traversal) -> Res<&MethodCall> {
        if let Call::Trait(path, _) = &self.call {
            if path
                .qself
                .as_ref()
                .is_some_and(|q| q.as_token.is_none() || !matches!(&*q.ty, Type::Infer(_)))
                || !path.path.segments[1].arguments.is_none()
            {
                return Err(
                    "infer the UnwrappedEnumerable receiver and put type arguments on the trait"
                        .into(),
                );
            }
            let generics = &path.path.segments[0].arguments;
            if !generics.is_none() {
                validate(scope, walk, generics)?;
            }
        }
        if let Some(decl) = self.declaration {
            validate(scope, walk, decl)?;
        }
        Ok(self)
    }
}

fn validate(scope: &Scope<'_>, walk: &Traversal, args: &PathArguments) -> Res<()> {
    let PathArguments::AngleBracketed(g) = args else {
        return Err("use UnwrappedIter<_, T, E>".into());
    };
    let mut it = g.args.iter();
    let (
        Some(GenericArgument::Type(Type::Infer(_))),
        Some(GenericArgument::Type(item)),
        Some(GenericArgument::Type(error)),
        None,
    ) = (it.next(), it.next(), it.next(), it.next())
    else {
        return Err("use three iterator arguments <_, T, E>".into());
    };
    let Some((ok, Some(err))) = walk.item.as_ref().and_then(|v| outcomes::parts(&v.ty)) else {
        return Err("unwrapped needs an iterator of Result items".into());
    };
    for (field, ty) in [(item, ok), (error, err)] {
        if !matches!(field, Type::Infer(_)) {
            let expected = scope.local_type(field)?;
            if &expected != ty {
                return Err(format!("unwrapped expected {expected:?}, got {ty:?}"));
            }
        }
    }
    Ok(())
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn bind_unwrapped_cursor(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let (syn::Pat::Type(p), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        let Type::Path(t) = &*p.ty else {
            return Ok(false);
        };
        let parts = &t.path.segments;
        if t.qself.is_some()
            || parts.len() != 1
            || parts[0].ident != "UnwrappedIter"
            || self.defs.types.contains_key("UnwrappedIter")
            || self.defs.names.aliases.contains_key("UnwrappedIter")
        {
            return Ok(false);
        }
        let mut pipe =
            Pipeline::parse(self, &init.expr).ok_or("expected an UnwrappedIter initializer")?;
        let Some(last) = pipe
            .adapters
            .last_mut()
            .filter(|m| m.method == "unwrapped" && init.diverge.is_none())
        else {
            return Err("UnwrappedIter needs an outer unwrapped adapter".into());
        };
        last.declaration = Some(&parts[0].arguments);
        let key = self.iterator_name(&p.pat, None)?;
        self.capture_cursor(key, pipe, None, code)?;
        Ok(true)
    }
}
