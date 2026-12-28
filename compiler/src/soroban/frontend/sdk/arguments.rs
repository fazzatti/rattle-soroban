//! Explicit type arguments on SDK methods have to constrain the *input*.
//! An implicit conversion to a Val in the following host call cannot make
//! a mismatched generic argument valid.
use super::*;
use syn::{ExprMethodCall, GenericArgument, Type};

pub(in crate::soroban::frontend) fn types<const N: usize>(
    m: &ExprMethodCall,
) -> Res<[Option<&Type>; N]> {
    let Some(g) = &m.turbofish else {
        return Ok([None; N]);
    };
    if g.args.len() != N {
        return Err(format!("{} expects {N} type argument(s)", m.method));
    }
    let mut types = [None; N];
    for (slot, arg) in types.iter_mut().zip(&g.args) {
        let GenericArgument::Type(t) = arg else {
            return Err(format!("{} expects type arguments", m.method));
        };
        if !matches!(t, Type::Infer(_)) {
            *slot = Some(t);
        }
    }
    Ok(types)
}

impl Scope<'_> {
    fn service_input(&mut self, value: &E, ty: &Ty) -> Res<Expr> {
        let v = self.expression(value, Some(ty))?;
        if v.ty != *ty {
            return Err(format!("SDK type argument expects {ty:?}, got {:?}", v.ty));
        }
        Ok(v)
    }

    pub(in crate::soroban::frontend) fn service_argument(
        &mut self,
        value: &E,
        declared: Option<&Type>,
    ) -> Res<Expr> {
        let Some(mut t) = declared else {
            return self.expr(value, None);
        };
        let mut depth = 0;
        while let Type::Reference(r) = t {
            if r.mutability.is_some() {
                return Err("expected a shared SDK argument".into());
            }
            if matches!(&*r.elem, Type::Path(p) if p.path.is_ident("str")) {
                return self.borrowed_text(value);
            }
            if matches!(&*r.elem, Type::Slice(s) if self.defs.names.parse(&s.elem)?==Ty::U8) {
                return self.native_slice(value, Ty::U8);
            }
            depth += 1;
            t = &r.elem;
        }
        if depth != self.reference_depth(value) {
            return Err("wrong reference depth for SDK type argument".into());
        }
        if matches!(t, Type::Infer(_)) {
            return self.expr(value, None);
        }
        self.service_input(events::operand(value).0, &self.defs.names.parse(t)?)
    }

    // Topics and constructor arguments both accept () and tuples through
    // arity 13. Keep their literal fast path and source evaluation order.
    pub(in crate::soroban::frontend) fn service_fields(
        &mut self,
        tuple: &syn::ExprTuple,
        declared: Option<&Type>,
    ) -> Res<Vec<Expr>> {
        let values = &tuple.elems;
        let wrong = "wrong tuple length for SDK type argument";
        match declared {
            None => values.iter().map(|e| self.expr(e, None)).collect(),
            Some(Type::Tuple(t)) => {
                if t.elems.len() != values.len() {
                    return Err(wrong.into());
                }
                values
                    .iter()
                    .zip(&t.elems)
                    .map(|(v, ty)| {
                        self.service_argument(v, (!matches!(ty, Type::Infer(_))).then_some(ty))
                    })
                    .collect()
            }
            Some(t) => match self.defs.names.parse(t)? {
                Ty::Void if values.is_empty() => Ok(vec![]),
                Ty::Tuple(ts) if ts.len() == values.len() => values
                    .iter()
                    .zip(ts)
                    .map(|(v, ty)| self.service_input(v, &ty))
                    .collect(),
                _ => Err(wrong.into()),
            },
        }
    }

    // Rust builds the entire tuple before the SDK calls IntoVal on any
    // field. Keep operand code separate from conversion code, including
    // for a private encoder which reads a later field's storage write.
    // Already wire-safe operands can be packed directly when no further
    // argument needs to run between these two phases.
    pub(in crate::soroban::frontend) fn service_words(
        &mut self,
        fields: Vec<Expr>,
        force_capture: bool,
        operands: &mut Code,
    ) -> Res<Vec<Expr>> {
        let capture = force_capture || fields.iter().any(|v| v.ty.wire_safe().is_err());
        fields
            .into_iter()
            .map(|field| {
                let value = if capture {
                    self.save(field, operands)
                } else {
                    field
                };
                self.convert_sdk(value, Ty::Val, false)
            })
            .collect()
    }
}
