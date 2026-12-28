//! A sized Box owns its pointee. All supported values already occupy
//! one Wasm word, so a box needs no second allocation or pointer. Preserve
//! the distinct source type and the original place for every mutable view.
use super::*;
use borrows::{strip, Place};

mod convert;
pub(super) use convert::slice_type;
mod opaque;
mod pin;
mod uninit;

fn operation(c: &syn::ExprCall) -> Option<(&syn::PathSegment, &syn::PathSegment)> {
    let E::Path(p) = strip(&c.func) else {
        return None;
    };
    let seg = &p.path.segments;
    if p.qself.is_some() || !types::alloc_box(&p.path) || seg.len() != 4 {
        return None;
    }
    Some((&seg[2], &seg[3]))
}

fn pointee(segment: &syn::PathSegment) -> Res<Option<&syn::Type>> {
    match &segment.arguments {
        syn::PathArguments::None => Ok(None),
        syn::PathArguments::AngleBracketed(g) if g.args.len() == 1 => {
            let syn::GenericArgument::Type(t) = &g.args[0] else {
                return Err("specify a sized Box pointee type".into());
            };
            Ok(Some(t))
        }
        _ => Err("Box needs exactly one pointee type".into()),
    }
}

pub(super) fn wrap(value: Expr) -> Expr {
    let ty = Ty::Boxed(Box::new(value.ty.clone()));
    value.array_view(ty)
}

pub(super) fn target(mut ty: &Ty) -> &Ty {
    while let Ty::Boxed(inner) | Ty::Pinned(inner) = ty {
        ty = inner;
    }
    ty
}

// Deref coercion for a field or inherent method can cross several boxes.
// A unary * in source code unwraps exactly one layer instead.
pub(super) fn peel(value: Expr) -> Expr {
    if matches!(value.ty, Ty::Boxed(_) | Ty::Pinned(_)) {
        let ty = target(&value.ty).clone();
        value.array_view(ty)
    } else {
        value
    }
}

pub(super) fn peel_place(mut place: Place, value: Expr) -> (Place, Expr) {
    let mut current = &value.ty;
    while let Ty::Boxed(t) | Ty::Pinned(t) = current {
        place = place.boxed(current);
        current = t;
    }
    (place, peel(value))
}

// An explicit self: Box<Self> consumes an existing owned box. The
// compiler must never manufacture one for an unboxed receiver.
pub(super) fn method_value(value: Expr, mode: parse::receivers::Mode) -> Res<Expr> {
    if mode != parse::receivers::Mode::Boxed {
        return Ok(peel(value));
    }
    if !matches!(value.ty, Ty::Boxed(_)) {
        return Err("this method requires an owned Box<Self> receiver".into());
    }
    let ty = Ty::Boxed(Box::new(target(&value.ty).clone()));
    Ok(if ty == value.ty {
        value
    } else {
        value.array_view(ty)
    })
}

pub(super) fn update(base: Expr, change: impl FnOnce(Expr) -> Expr) -> Expr {
    if matches!(base.ty, Ty::Boxed(_) | Ty::Pinned(_)) {
        let ty = base.ty.clone();
        change(peel(base)).array_view(ty)
    } else {
        change(base)
    }
}

fn inner(ty: &Ty) -> Option<&Ty> {
    match ty {
        Ty::Boxed(t) | Ty::Pinned(t) => Some(t),
        _ => None,
    }
}

fn contents(value: Expr) -> Res<Expr> {
    let ty = inner(&value.ty)
        .ok_or("unsupported unary operator")?
        .clone();
    Ok(value.array_view(ty))
}

impl Scope<'_> {
    pub(super) fn boxed_call(&mut self, c: &syn::ExprCall, hint: Option<&Ty>) -> Res<Option<Expr>> {
        if let Some(v) = self.box_conversion_call(c, hint)? {
            return Ok(Some(v));
        }
        let Some((head, method)) = operation(c) else {
            return self.pin_constructor(c, hint);
        };
        let name = method.ident.to_string();
        if !method.arguments.is_none() {
            return Err("put the type argument on Box::<T>".into());
        }
        if name == "write" {
            return self.write_box(head, c, hint).map(Some);
        }
        if name == "leak" {
            return self.leak_box(c).map(|(_, v)| Some(v));
        }
        if matches!(name.as_str(), "new" | "pin" | "from")
            && c.args
                .first()
                .is_some_and(|e| self.reference_depth(e) > 0 || matches!(strip(e), E::Reference(_)))
        {
            return Err("construct a sized Box from an owned value".into());
        }
        let expected = match pointee(head)? {
            None => hint.and_then(inner).cloned(),
            Some(t) => {
                let t = self.local_type(t)?;
                t.valid(self.defs)?;
                Some(t)
            }
        };
        let value = match name.as_str() {
            "pin" => {
                count("Box::pin", c.args.len(), 1)?;
                let v = self.expr(&c.args[0], expected.as_ref())?;
                return Ok(Some(pin::wrap(v)));
            }
            "into_pin" => {
                count("Box::into_pin", c.args.len(), 1)?;
                return self.pin_owned(&c.args[0], expected.as_ref()).map(Some);
            }
            "new" | "from" => {
                count(&name, c.args.len(), 1)?;
                self.expr(&c.args[0], expected.as_ref())?
            }
            "default" => {
                count(&name, c.args.len(), 0)?;
                self.defs
                    .default_value(expected.as_ref().ok_or("specify the Box default type")?)?
            }
            _ => return Err(format!("unsupported alloc::boxed::Box operation {name}")),
        };
        Ok(Some(wrap(value)))
    }

    pub(super) fn boxed_deref(&mut self, input: &E, hint: Option<&Ty>) -> Res<Expr> {
        if self.boxed_slice_slot(input).is_some() {
            return self.expr(input, None);
        }
        if !self.spec {
            if let Some(v) = self.deref_mutable(input)? {
                return Ok(v);
            }
        }
        if let E::Call(c) = strip(input) {
            let expected = hint.map(|t| Ty::Boxed(Box::new(t.clone())));
            if let Some(v) = self.boxed_call(c, expected.as_ref())? {
                return contents(v);
            }
        }
        contents(self.expr(input, None)?)
    }

    pub(super) fn box_view(&self, m: &syn::ExprMethodCall) -> Option<Ty> {
        if (m.method == "as_ref" || m.method == "as_mut")
            && m.args.is_empty()
            && m.turbofish.is_none()
        {
            let ty = self.receiver_type(&m.receiver)?;
            if self.boxed_slice_slot(&m.receiver).is_some() {
                Some(ty)
            } else {
                inner(&ty).cloned()
            }
        } else {
            None
        }
    }

    pub(super) fn boxed_borrow(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        if m.method == "as_mut" {
            if self.spec {
                return Err("mutable views belong in the contract body".into());
            }
            Ok(self.boxed_place(&m.receiver)?.1)
        } else if self.boxed_slice_slot(&m.receiver).is_some() {
            self.expr(&m.receiver, None)
        } else {
            contents(self.expr(&m.receiver, None)?)
        }
    }

    // A reference dereference takes priority over the Box it points at.
    // For p: &mut Box<T>, *p replaces the box and **p writes to T.
    pub(super) fn derefs_box(&self, expr: &E) -> bool {
        !matches!(strip(expr), E::Reference(_))
            && self.reference_depth(expr) == 0
            && matches!(self.receiver_type(expr), Some(Ty::Boxed(_) | Ty::Pinned(_)))
    }

    pub(super) fn borrowed_box(&self, input: &E) -> bool {
        match strip(input) {
            E::Reference(_) | E::Index(_) => true,
            E::Field(f) => self.borrowed_box(&f.base),
            E::Unary(u) => self.borrowed_box(&u.expr),
            _ => self.reference_depth(input) > 0,
        }
    }

    pub(super) fn boxed_place(&mut self, input: &E) -> Res<(Place, Expr)> {
        let (place, value) = match strip(input) {
            E::MethodCall(_) | E::Reference(_) | E::Try(_) => self.mutable_place(input)?,
            _ => self.mutable_place(&syn::parse_quote!(&mut #input))?,
        };
        if self.references.contains_key(&place.slot) && !self.aliases.contains_key(&place.slot) {
            return Err("cannot mutate a box through a shared borrow".into());
        }
        if self.boxed_slice_slot(input).is_some() {
            Ok((place, value))
        } else {
            Ok((place.boxed(&value.ty), contents(value)?))
        }
    }

    // Pattern payload writes rebuild the enum or outcome in its original
    // owner. Keep the root loan active even through a chain of boxes.
    pub(super) fn pattern_slot(&self, source: &E) -> Res<u32> {
        let mut root = strip(source);
        while let E::Unary(syn::ExprUnary {
            op: syn::UnOp::Deref(_),
            expr,
            ..
        }) = root
        {
            root = strip(expr);
        }
        if matches!(self.receiver_type(root), Some(Ty::Boxed(_) | Ty::Pinned(_))) {
            self.writable(root)
        } else {
            self.writable(source)
        }
    }
}
