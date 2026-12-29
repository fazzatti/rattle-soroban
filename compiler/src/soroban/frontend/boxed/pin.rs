//! A Pin owns a distinct Box or borrows a concrete movable place. It
//! carries no address. No unsafe projection or custom pinning promise can
//! be expressed by the supported local data types.
use super::*;
use syn::{ExprCall, ExprMethodCall, Pat, Type};

pub(super) fn wrap(v: Expr) -> Expr {
    let ty = Ty::Pinned(Box::new(v.ty.clone()));
    v.array_view(ty)
}

#[derive(Clone, Copy)]
struct View<'a> {
    root: &'a E,
    mutable: bool,
    boxed: bool,
}

fn pin_op(call: &ExprCall, method: &str) -> bool {
    let E::Path(p) = strip(&call.func) else {
        return false;
    };
    let seg = &p.path.segments;
    p.qself.is_none()
        && seg.len() == 2
        && seg[0].ident == "Pin"
        && seg[1].ident == method
        && seg.iter().all(|s| s.arguments.is_none())
}

impl Scope<'_> {
    fn pin_alias(&self, e: &E) -> Option<bool> {
        let slot = self.names.get(&path(strip(e)).ok()?)?.0;
        self.pin_views
            .contains(&slot)
            .then_some(self.aliases.contains_key(&slot))
    }

    fn pin_view<'e>(&self, e: &'e E) -> Option<View<'e>> {
        match strip(e) {
            E::MethodCall(m)
                if m.args.is_empty()
                    && m.turbofish.is_none()
                    && (m.method == "as_mut" || m.method == "as_ref") =>
            {
                let root = &*m.receiver;
                let mutable = m.method == "as_mut";
                let boxed = matches!(self.receiver_type(root), Some(Ty::Pinned(_)));
                if boxed
                    || self
                        .pin_alias(root)
                        .is_some_and(|writable| !mutable || writable)
                {
                    Some(View {
                        root,
                        mutable,
                        boxed,
                    })
                } else {
                    None
                }
            }
            E::Call(c) if pin_op(c, "new") && c.args.len() == 1 => {
                let root = strip(&c.args[0]);
                let E::Reference(r) = root else { return None };
                Some(View {
                    root,
                    mutable: r.mutability.is_some(),
                    boxed: false,
                })
            }
            E::Path(_) => self.pin_alias(e).map(|mutable| View {
                root: e,
                mutable,
                boxed: false,
            }),
            _ => None,
        }
    }

    fn pin_place(&mut self, view: View) -> Res<(Place, Expr)> {
        if !view.mutable || self.spec {
            return Err("mutating a pin requires an exclusive view in the body".into());
        }
        if view.boxed {
            self.boxed_place(view.root)
        } else {
            self.mutable_place(view.root)
        }
    }

    fn read_view(&mut self, view: View) -> Res<Expr> {
        if view.mutable {
            return self.pin_place(view).map(|(_, v)| v);
        }
        let value = self.expr(view.root, None)?;
        if view.boxed {
            contents(value)
        } else {
            Ok(value)
        }
    }

    pub(in crate::soroban::frontend) fn bind_pin_view(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let Some(init) = &local.init else {
            return Ok(false);
        };
        let Some(view) = self.pin_view(&init.expr) else {
            return Ok(false);
        };
        let (pat, expected) = match &local.pat {
            Pat::Type(p) => {
                let err = "annotate a pin view as Pin<&T> or Pin<&mut T>";
                let Type::Path(ty) = &*p.ty else {
                    return Err(err.into());
                };
                let head = ty.path.segments.last().unwrap();
                let Some(Type::Reference(r)) = pointee(head)? else {
                    return Err(err.into());
                };
                if head.ident != "Pin" || r.mutability.is_some() != view.mutable {
                    return Err(err.into());
                }
                (&*p.pat, Some(self.local_type(&r.elem)?))
            }
            pat => (pat, None),
        };
        let Pat::Ident(id) = pat else {
            return Err("bind a pin view to one local name".into());
        };
        if id.subpat.is_some() || id.by_ref.is_some() || init.diverge.is_some() {
            return Err("bind the pin view directly".into());
        }
        let (place, value) = if view.mutable {
            let (place, value) = self.pin_place(view)?;
            (Some(place), value)
        } else {
            (None, self.read_view(view)?)
        };
        if expected.is_some_and(|t| t != value.ty) {
            return Err("pin view pointee type does not match the binding".into());
        }
        let slot = self.locals.len() as u32;
        if let Some(place) = place {
            self.bind_borrow(&id.ident, place, value, code)?;
        } else {
            self.bind_shared(pat, value, 1, code)?;
        }
        self.pin_views.insert(slot);
        Ok(true)
    }

    pub(in crate::soroban::frontend) fn pin_getter(&self, m: &ExprMethodCall) -> bool {
        (m.method == "get_mut" || m.method == "get_ref")
            && m.args.is_empty()
            && m.turbofish.is_none()
            && self.pin_view(&m.receiver).is_some()
    }

    pub(in crate::soroban::frontend) fn pin_getter_type(&self, m: &ExprMethodCall) -> Option<Ty> {
        if !self.pin_getter(m) {
            return None;
        }
        let view = self.pin_view(&m.receiver)?;
        let ty = self.receiver_type(view.root)?;
        if view.boxed {
            inner(&ty).cloned()
        } else {
            Some(ty)
        }
    }

    pub(in crate::soroban::frontend) fn pin_access(&mut self, e: &E) -> Res<Option<(Place, Expr)>> {
        let view = match strip(e) {
            E::Call(c) if operation(c).is_some_and(|(_, m)| m.ident == "leak") => {
                return self.leak_box(c).map(Some)
            }
            E::Call(c) if pin_op(c, "into_inner") && c.args.len() == 1 => {
                self.pin_view(&c.args[0]).filter(|v| v.mutable)
            }
            E::MethodCall(m)
                if m.method == "get_mut" && m.args.is_empty() && m.turbofish.is_none() =>
            {
                self.pin_view(&m.receiver)
            }
            _ => None,
        };
        view.map(|v| self.pin_place(v)).transpose()
    }

    pub(in crate::soroban::frontend) fn pin_method(
        &mut self,
        m: &ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        if m.turbofish.is_some() {
            return Ok(None);
        }
        if m.method == "into" {
            if let Some(Ty::Pinned(t)) = hint {
                count("into", m.args.len(), 0)?;
                return self.pin_owned(&m.receiver, Some(t)).map(Some);
            }
        }
        if self.pin_getter(m) {
            let v = self.pin_view(&m.receiver).unwrap();
            if (m.method == "get_mut") != v.mutable {
                return Err("use get_mut for Pin<&mut T> and get_ref for Pin<&T>".into());
            }
            return self.read_view(v).map(Some);
        }
        if m.method != "set" {
            return Ok(None);
        }
        let v = if matches!(self.receiver_type(&m.receiver), Some(Ty::Pinned(_))) {
            View {
                root: &m.receiver,
                mutable: true,
                boxed: true,
            }
        } else if let Some(v) = self.pin_view(&m.receiver) {
            v
        } else {
            return Ok(None);
        };
        count("Pin::set", m.args.len(), 1)?;
        let (place, input) = self.pin_place(v)?;
        let next = self.expr(&m.args[0], Some(&input.ty))?;
        if assignment::writes_local(&next.code, place.slot) {
            return Err(
                "Pin::set cannot replace its receiver while evaluating the argument".into(),
            );
        }
        let mut code = input.code;
        code.push(Step::Drop);
        place.store(self, next, &mut code);
        Ok(Some(pattern::append(code, Expr::void())))
    }

    pub(super) fn take_owned(&mut self, e: &E, expected: Option<&Ty>) -> Res<Expr> {
        if matches!(strip(e), E::Reference(_)) || self.reference_depth(e) > 0 {
            return Err("cannot consume a borrowed allocation".into());
        }
        let value = self.expr(e, expected)?;
        if let Some(&(slot, _)) = path(strip(e))
            .ok()
            .as_ref()
            .and_then(|id| self.names.get(id))
        {
            self.consume_allocation(slot)?;
        }
        Ok(value)
    }

    pub(super) fn pin_owned(&mut self, e: &E, expected: Option<&Ty>) -> Res<Expr> {
        let ty = expected.map(|t| Ty::Boxed(Box::new(t.clone())));
        let v = self.take_owned(e, ty.as_ref())?;
        let Ty::Boxed(t) = &v.ty else {
            return Err("pin an owned Box<T> or a direct reference".into());
        };
        let target = Ty::Pinned(t.clone());
        Ok(v.array_view(target))
    }

    pub(super) fn pin_constructor(&mut self, c: &ExprCall, hint: Option<&Ty>) -> Res<Option<Expr>> {
        if self.defs.types.contains_key("Pin") || self.defs.names.local_records.contains("Pin") {
            return Ok(None);
        }
        if pin_op(c, "new") || pin_op(c, "from") {
            count("Pin", c.args.len(), 1)?;
            if pin_op(c, "new") && matches!(strip(&c.args[0]), E::Reference(_)) {
                let expr = E::Call(c.clone());
                let view = self.pin_view(&expr).unwrap();
                return self.read_view(view).map(Some);
            }
            return self.pin_owned(&c.args[0], hint.and_then(inner)).map(Some);
        }
        if pin_op(c, "into_inner") {
            count("Pin::into_inner", c.args.len(), 1)?;
            if let Some(view) = self.pin_view(&c.args[0]) {
                return self.read_view(view).map(Some);
            }
            let expected = hint
                .and_then(inner)
                .map(|t| Ty::Pinned(Box::new(t.clone())));
            let v = self.take_owned(&c.args[0], expected.as_ref())?;
            let Ty::Pinned(t) = &v.ty else {
                return Err("Pin::into_inner expects a pinned value".into());
            };
            let ty = Ty::Boxed(t.clone());
            return Ok(Some(v.array_view(ty)));
        }
        Ok(None)
    }

    pub(super) fn leak_box(&mut self, c: &ExprCall) -> Res<(Place, Expr)> {
        count("Box::leak", c.args.len(), 1)?;
        let (head, op) = operation(c).unwrap();
        if self.spec || !op.arguments.is_none() {
            return Err("leak an owned Box in the function body".into());
        }
        let ty = pointee(head)?
            .map(|t| {
                let ty = syn::parse_quote!(alloc::boxed::Box<#t>);
                self.local_type(&ty)
            })
            .transpose()?;
        let owner = self.boxed_slice_slot(&c.args[0]);
        let value = self.take_owned(&c.args[0], ty.as_ref())?;
        let inner = if matches!(value.ty, Ty::Boxed(_)) {
            contents(value)?
        } else if matches!(value.ty, Ty::Slice(..)) && self.boxed_slice_input(&c.args[0]) {
            value
        } else {
            return Err("Box::leak needs an owned Box<T>".into());
        };
        // The isolated, unnameable slot remains alive for the enclosing
        // call. Only the returned exclusive reference can mutate it.
        let mut code = vec![];
        let slot = self.save_position(inner, &mut code);
        if let Some(source) = owner {
            self.remember_position(slot, source);
        }
        Ok((Place::whole(slot), pattern::append(code, self.get(slot))))
    }
}
