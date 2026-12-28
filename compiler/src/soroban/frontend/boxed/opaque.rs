//! Erased boxes may be opened only by type-checked downcast. Their
//! concrete type is fixed at construction, including the distinction
//! between pointer-sized and fixed-width integers on wasm32. A failed
//! probe returns the same erased box, still available for another test.
use super::*;
use syn::{ExprCall, ExprMethodCall, GenericArgument, Pat, Type, TypeParamBound};

fn erased(ty: &Type) -> Res<bool> {
    let Type::Path(p) = ty else { return Ok(false) };
    if p.qself.is_some() || p.path.segments.len() != 3 || !types::alloc_box(&p.path) {
        return Ok(false);
    }
    let Ok(Some(Type::TraitObject(traits))) = pointee(&p.path.segments[2]) else {
        return Ok(false);
    };
    if traits.dyn_token.is_none()
        || traits.bounds.len() != 1
        || !matches!(traits.bounds.first(),Some(TypeParamBound::Trait(b)) if b.path.is_ident("__core_any_Any")
            && b.lifetimes.is_none() && matches!(b.modifier,syn::TraitBoundModifier::None))
    {
        return Err("an erased box requires the ordinary core::any::Any trait".into());
    }
    Ok(true)
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn erase_box(
        &mut self,
        source: &E,
        ty: &Type,
    ) -> Res<Option<Expr>> {
        if !erased(ty)? {
            return Ok(None);
        }
        let value = self.take_owned(source, None)?;
        if matches!(value.ty, Ty::AnyBox(..)) {
            return Ok(Some(value));
        }
        let Ty::Boxed(item) = &value.ty else {
            return Err("erase a sized Box<T> as Box<dyn Any>".into());
        };
        let err = "erase directly from Box::new(value) to preserve the concrete type";
        let E::Call(c) = strip(source) else {
            return Err(err.into());
        };
        let Some((head, _)) = operation(c).filter(|(_, m)| m.ident == "new") else {
            return Err(err.into());
        };
        let input = &c.args[0];
        if !(item.primitive()
            || matches!(
                item.as_ref(),
                Ty::Char | Ty::Bool | Ty::LocalRecord(_) | Ty::LocalEnum(_) | Ty::Named(_)
            ))
        {
            return Err("erase a primitive or a concrete nongeneric local type".into());
        }
        let pointer = match pointee(head)? {
            Some(t) => self.pointer_annotation(t),
            None => self.pointer_source(input),
        };
        let target = Ty::AnyBox(item.clone(), pointer);
        Ok(Some(value.array_view(target)))
    }

    pub(in crate::soroban::frontend) fn bind_any_box(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let (Pat::Type(p), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        let Some(value) = self.erase_box(&init.expr, &p.ty)? else {
            return Ok(false);
        };
        if init.diverge.is_some()
            || !matches!(p.pat.as_ref(),Pat::Ident(id) if id.by_ref.is_none()&&id.subpat.is_none())
        {
            return Err("bind an erased box directly to a name".into());
        }
        self.bind_value(&p.pat, value, code)?;
        Ok(true)
    }

    pub(in crate::soroban::frontend) fn any_box_method(
        &mut self,
        m: &ExprMethodCall,
    ) -> Res<Option<Expr>> {
        if m.method != "is" && m.method != "downcast" {
            return Ok(None);
        }
        if let Some(t) = self.receiver_type(&m.receiver) {
            if !matches!(t, Ty::AnyBox(..)) {
                return Ok(None);
            }
        } else if self.defs.inherent.contains_key(&m.method.to_string()) {
            return Ok(None);
        }
        count(&m.method.to_string(), m.args.len(), 0)?;
        let Some(GenericArgument::Type(ty)) = m
            .turbofish
            .as_ref()
            .and_then(|g| g.args.first().filter(|_| g.args.len() == 1))
        else {
            return Err("specify one concrete downcast type".into());
        };
        let target = self.local_type(ty)?;
        target.valid(self.defs)?;
        let value = if m.method == "is" {
            self.expr(&m.receiver, None)?
        } else {
            self.take_owned(&m.receiver, None)?
        };
        let Ty::AnyBox(actual, pointer) = &value.ty else {
            return Err("downcast an erased Box<dyn Any>".into());
        };
        let found = **actual == target && *pointer == self.pointer_annotation(ty);
        if m.method == "is" {
            let mut code = value.code;
            code.push(Step::Drop);
            return Ok(Some(pattern::append(
                code,
                Expr::literal(Ty::Bool, u8::from(found)),
            )));
        }
        let ok = Ty::Boxed(Box::new(target));
        let result = Ty::LocalResult(Box::new(ok.clone()), Box::new(value.ty.clone()));
        Ok(Some(if found {
            outcomes::wrap(value.array_view(ok), &result)
        } else {
            outcomes::absent(Some(value), &result)
        }))
    }

    // The existing relative pointer model can observe non-nullness and
    // offsets. No address, raw dereference or allocator escapes the guest.
    pub(in crate::soroban::frontend) fn raw_box(&mut self, c: &ExprCall) -> Res<Option<Expr>> {
        let Some((head, op)) = operation(c) else {
            return Ok(None);
        };
        if op.ident != "into_raw" {
            return Ok(None);
        }
        if self.spec || !op.arguments.is_none() {
            return Err("consume the box in the contract body".into());
        }
        count("Box::into_raw", c.args.len(), 1)?;
        let expected = pointee(head)?
            .map(|t| self.local_type(t))
            .transpose()?
            .map(|t| Ty::Boxed(Box::new(t)));
        let value = self.take_owned(&c.args[0], expected.as_ref())?;
        if !matches!(value.ty, Ty::Boxed(_)) || slice_type(&value.ty) {
            return Err("Box::into_raw requires a sized owned box".into());
        }
        contents(value).map(Some)
    }
}
