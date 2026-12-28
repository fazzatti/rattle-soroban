//! AsRef and AsMut on SDK Val and Error. A borrowed Val can write
//! through a whole local. Error must never acquire a non-error tag.
use super::*;
use borrows::{strip, Place};
use syn::{GenericArgument, PathArguments};

impl Scope<'_> {
    // Only claim exact SDK views on named owners. In particular, leave
    // Option, Result, BytesN, Box and user-defined methods to their paths.
    pub(in super::super) fn sdk_word_view<'a>(&self, e: &'a E, mutable: bool) -> Option<&'a E> {
        let (method, name) = if mutable {
            ("as_mut", "AsMut")
        } else {
            ("as_ref", "AsRef")
        };
        let (owner, explicit) = match strip(e) {
            E::MethodCall(m)
                if m.method == method && m.args.is_empty() && m.turbofish.is_none() =>
            {
                (&*m.receiver, None)
            }
            E::Call(c) if c.args.len() == 1 => {
                let E::Path(f) = &*c.func else { return None };
                let path = &f.path.segments;
                if path.len() != 2 || path[1].ident != method || !path[1].arguments.is_none() {
                    return None;
                }
                let explicit = if path[0].ident == name {
                    if let PathArguments::AngleBracketed(a) = &path[0].arguments {
                        let Some(GenericArgument::Type(t)) = a.args.first() else {
                            return None;
                        };
                        if a.args.len() != 1 || self.defs.names.parse(t).ok()? != Ty::Val {
                            return None;
                        }
                    }
                    f.qself
                        .as_ref()
                        .map(|q| self.defs.names.parse(&q.ty))
                        .transpose()
                        .ok()?
                } else {
                    Some(self.defs.names.parse(&super::owner(&f.path)).ok()?)
                };
                let E::Reference(r) = strip(&c.args[0]) else {
                    return None;
                };
                if r.mutability.is_some() != mutable {
                    return None;
                }
                (&*r.expr, explicit)
            }
            _ => return None,
        };
        let &(slot, _) = self.names.get(&path(strip(owner)).ok()?)?;
        let ty = &self.locals[slot as usize];
        (matches!(ty, Ty::Error | Ty::Val) && explicit.as_ref().is_none_or(|t| t == ty))
            .then_some(owner)
    }

    pub(in super::super) fn sdk_word_assignment(&mut self, lhs: &E, rhs: &E) -> Res<Option<Expr>> {
        let Some(owner) = self.sdk_word_view(lhs, true) else {
            return Ok(None);
        };
        let slot = self.writable(owner)?;
        if self.locals[slot as usize] != Ty::Error {
            return Ok(None);
        }
        // Restore the typed source of the *last* conversion; a previous
        // cast or an arbitrarily forged Val is not evidence of the tag.
        let mut src = self.expression(rhs, Some(&Ty::Val))?;
        if !matches!(src.code.last(), Some(Step::Call(Call {
            op: Op::Convert, args, ret: Ty::Val,
        })) if args == &[Ty::Error])
        {
            return Err("an Error::as_mut assignment requires Val::from(an_error) to preserve the Error tag".into());
        }
        src.code.pop();
        src.ty = Ty::Error;
        let mut code = vec![];
        Place::whole(slot).store(self, src, &mut code);
        Ok(Some(pattern::append(code, Expr::void())))
    }
}
