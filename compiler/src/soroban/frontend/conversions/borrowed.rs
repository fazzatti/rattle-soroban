//! Vec lookups take impl Borrow<T>. A private implementation supplies
//! the item before the SDK invokes T's encoder. Keep insertion, ordinary
//! arguments and map keys on their independent conversion paths.
use super::*;
use syn::{GenericArgument as Arg, PathArguments as Args, Type};

impl Defs {
    pub(in crate::soroban) fn borrowable(&self, from: &Ty, to: &Ty) -> bool {
        from == to
            || matches!((from, to), (Ty::BytesN(_), Ty::Bytes))
            || self.conversion(from, to, "borrow").is_some()
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn borrow_as(
        &mut self,
        source: Expr,
        target: &Ty,
    ) -> Res<Expr> {
        if source.ty == *target || matches!((&source.ty, target), (Ty::BytesN(_), Ty::Bytes)) {
            source.expect(target)
        } else {
            self.user_conversion("borrow", source, target.clone())
        }
    }

    pub(super) fn qualified_borrow(
        &mut self,
        c: &syn::ExprCall,
        path: &syn::ExprPath,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let parts = &path.path.segments;
        if parts.len() != 2
            || parts[0].ident != "Borrow"
            || parts[1].ident != "borrow"
            || self.defs.names.local_traits.contains_key("Borrow")
        {
            return Ok(None);
        }
        count("Borrow::borrow", c.args.len(), 1)?;
        let err = "write Borrow::<Item>::borrow(&key) or give the result a shared item type";
        if !parts[1].arguments.is_none() {
            return Err(err.into());
        }
        let dest = match &parts[0].arguments {
            Args::None => None,
            Args::AngleBracketed(g) if g.args.len() == 1 => match &g.args[0] {
                Arg::Type(Type::Infer(_)) => None,
                Arg::Type(t) => Some(self.defs.names.parse(t)?),
                _ => return Err(err.into()),
            },
            _ => return Err(err.into()),
        };
        let target = dest.as_ref().or(hint).ok_or(err)?;
        let owner = path
            .qself
            .as_ref()
            .map(|q| q.ty.as_ref())
            .filter(|t| !matches!(t, Type::Infer(_)));
        let key = self.qualified_input(&c.args[0], owner)?;
        self.borrow_as(key, target).map(Some)
    }

    // A named local, constructor or typed private call has a known
    // receiver. Look up its trait implementation without emitting code
    // or evaluating the argument twice. Leave inference for ordinary
    // literals, Option items and byte views to collection_arg.
    pub(in crate::soroban::frontend) fn search_argument(&mut self, arg: &E, ty: &Ty) -> Res<Expr> {
        if !self.defs.no_user_conversions() {
            let value = match borrows::strip(arg) {
                E::Block(b) => match b.block.stmts.last() {
                    Some(syn::Stmt::Expr(e, None)) => e,
                    _ => arg,
                },
                _ => arg,
            };
            if let Some(owner) = self
                .trait_receiver(value)
                .filter(|owner| owner != ty && self.defs.conversion(owner, ty, "borrow").is_some())
            {
                if self.reference_depth(value) != 0 {
                    return Err("pass the private Borrow wrapper by value to the Vec lookup".into());
                }
                let key = self.expr(arg, Some(&owner))?;
                let item = self.borrow_as(key, ty)?;
                return self.collection_word(item, ty);
            }
        }
        self.collection_arg(arg, ty)
    }
}
