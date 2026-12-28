//! The SDK accepts RangeBounds<u32> by value. Capture both tuple
//! arguments before the checked endpoint shifts, even for saved pairs.
use super::*;
use std::rc::Rc;

#[derive(Clone)]
pub(in crate::soroban::frontend) struct SliceBounds([Option<(Expr, bool)>; 2]);

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn bind_slice_pair(
        &mut self,
        local: &syn::Local,
        init: &syn::LocalInit,
        code: &mut Code,
    ) -> Res<bool> {
        let E::Tuple(pair) = borrows::strip(&init.expr) else {
            return Ok(false);
        };
        if !self.bound_constructors(pair) {
            return Ok(false);
        }
        let (pat, decl) = match &local.pat {
            syn::Pat::Type(t) => (&*t.pat, Some(&*t.ty)),
            pat => (pat, None),
        };
        let syn::Pat::Ident(id) = pat else {
            return Err("bind the slice bounds to a name".into());
        };
        let key = id.ident.to_string();
        if id.by_ref.is_some()
            || id.subpat.is_some()
            || key == "result"
            || self.env == Some(&key)
            || self.defs.storage.contains_key(&key)
            || init.diverge.is_some()
        {
            return Err("bind the slice bounds to a fresh name".into());
        }
        let bounds = self.slice_pair(pair, decl, code)?;
        self.names.remove(&key);
        self.handles
            .insert(key, sdk::Handle::SliceBounds(Rc::new(bounds)));
        Ok(true)
    }

    fn slice_pair(
        &mut self,
        pair: &syn::ExprTuple,
        decl: Option<&syn::Type>,
        code: &mut Code,
    ) -> Res<SliceBounds> {
        let [lower, upper] = self.bound_pair(pair, &Ty::U32, decl)?;
        let mut capture = |(e, included): (&E, bool)| {
            let v = self.slice_index(e)?;
            Ok::<_, String>((self.save(v, code), included))
        };
        Ok(SliceBounds([
            lower.map(&mut capture).transpose()?,
            upper.map(capture).transpose()?,
        ]))
    }

    fn slice_index(&mut self, e: &E) -> Res<Expr> {
        let x = self.expression(e, Some(&Ty::U32))?;
        self.inference.constrain(&x, &Ty::U32);
        if x.ty != Ty::U32 || self.pointer_endpoint(e) {
            return Err("SDK slice bounds must be u32".into());
        }
        Ok(x)
    }

    pub(in crate::soroban::frontend) fn pointer_endpoint(&self, e: &E) -> bool {
        // These forms carry an explicit Rust pointer-sized type even
        // though they occupy the same low-level slot as u32 on wasm32.
        matches!(
            borrows::strip(e),
            E::Lit(_) | E::Cast(_) | E::Path(_) | E::Reference(_)
        ) && self.pointer_source(e)
    }

    fn slice_limits(&mut self, arg: &E, recv: &Expr, code: &mut Code) -> Res<(Expr, Expr)> {
        let arg = borrows::strip(arg);
        let pair = match arg {
            E::Range(r) => {
                // Direct ranges need no extra locals. Lower precedes upper
                // in the host call and only the upper can need a shift.
                let lo = r
                    .start
                    .as_deref()
                    .map(|e| self.slice_index(e))
                    .transpose()?;
                let hi = r.end.as_deref().map(|e| self.slice_index(e)).transpose()?;
                SliceBounds([
                    lo.map(|v| (v, true)),
                    hi.map(|v| (v, matches!(r.limits, syn::RangeLimits::Closed(_)))),
                ])
            }
            E::Tuple(pair) => self.slice_pair(pair, None, code)?,
            _ => match self.handle(arg) {
                Some(sdk::Handle::SliceBounds(bounds)) if !matches!(arg, E::Reference(_)) => {
                    (*bounds).clone()
                }
                _ => return self.slice_span(arg, recv, code),
            },
        };
        let [lower, upper] = pair.0;
        let lo = match lower {
            Some((v, true)) => v,
            Some((v, false)) => self.arithmetic("+", v, slices::num(1))?,
            None => slices::num(0),
        };
        let hi = match upper {
            Some((v, false)) => v,
            Some((v, true)) => self.arithmetic("+", v, slices::num(1))?,
            None => self.method(recv.clone(), "len", vec![], None)?,
        };
        Ok((lo, hi))
    }

    pub(in crate::soroban::frontend) fn sdk_slice(&mut self, value: Expr, range: &E) -> Res<Expr> {
        let mut code = vec![];
        let recv = self.save(value, &mut code);
        let (start, end) = self.slice_limits(range, &recv, &mut code)?;
        let ty = recv.ty.clone();
        let id = if ty == Ty::Bytes {
            "bytes_slice"
        } else {
            "vec_slice"
        };
        Ok(pattern::append(
            code,
            host_expr(id, vec![recv, start, end], ty),
        ))
    }
}
