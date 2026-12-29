//! A str view starts at a checked UTF-8 byte boundary. Its relative
//! pointer has byte stride and the same origin as the source byte window.
use super::*;

fn from_utf8(input: &E) -> Option<&E> {
    let E::MethodCall(take) = input else {
        return None;
    };
    if take.method != "unwrap" && take.method != "expect" {
        return None;
    }
    let E::Call(c) = strip(&take.receiver) else {
        return None;
    };
    if !matches!(
        path(&c.func).as_deref(),
        Ok("str::from_utf8" | "core::str::from_utf8")
    ) {
        return None;
    }
    c.args.first().map(reference)
}

impl Scope<'_> {
    fn named_text(&self, e: &E) -> Option<u32> {
        let slot = self.names.get(&path(strip(e)).ok()?)?.0;
        matches!(self.locals[slot as usize], Ty::Text(_) | Ty::OwnedText).then_some(slot)
    }

    fn text_position_data(&self, slot: u32) -> Res<Expr> {
        let value = self.get(slot);
        if value.ty == Ty::OwnedText {
            Ok(value.array_view(Ty::Slice(Box::new(Ty::U8), u32::MAX)))
        } else {
            text::data(value)
        }
    }

    fn text_position_window(
        &mut self,
        slot: u32,
        r: &syn::ExprRange,
        code: &mut Code,
    ) -> Res<(Span, Expr)> {
        let bytes = self.save(self.text_position_data(slot)?, code);
        let n = self.save(arrays::len(&bytes), code);
        let b = self.text_bounds(&bytes, &n, r, code)?;
        require(code, b.valid);
        let lo = self.get(b.start);
        let hi = self.get(b.end);
        let part = text::text_range(&bytes, lo.clone(), hi.clone());
        let span = Span {
            origin: self.origin(slot).plus(lo.clone()),
            ty: Ty::U8,
            len: calc("-", hi, lo),
        };
        Ok((span, part))
    }

    pub(super) fn bind_text_position(
        &mut self,
        init: &E,
        pat: &syn::Pat,
        annotation: Option<&syn::Type>,
        code: &mut Code,
    ) -> Res<bool> {
        let (origin, value) = match init {
            E::Reference(r) if r.mutability.is_none() => {
                let E::Index(ix) = strip(&r.expr) else {
                    return Ok(false);
                };
                let Some(slot) = self.named_text(&ix.expr) else {
                    return Ok(false);
                };
                self.available(slot)?;
                let E::Range(range) = strip(&ix.index) else {
                    return Ok(false);
                };
                let (span, part) = self.text_position_window(slot, range, code)?;
                (span.origin, part)
            }
            E::MethodCall(m) if m.method == "as_bytes" || m.method == "as_str" => {
                let Some(slot) = self.named_text(&m.receiver) else {
                    return Ok(false);
                };
                (self.origin(slot), self.expr(init, None)?)
            }
            _ => {
                let Some(source) = from_utf8(init) else {
                    return Ok(false);
                };
                let Some(&(slot, _)) = path(source).ok().as_ref().and_then(|s| self.names.get(s))
                else {
                    return Ok(false);
                };
                (self.origin(slot), self.expr(init, None)?)
            }
        };
        if let Some(ty) = annotation {
            let valid = matches!(ty,syn::Type::Reference(r)
            if r.mutability.is_none() && match (&*r.elem,&value.ty){
                (syn::Type::Path(t),Ty::Text(_))=>t.path.is_ident("str"),
                (syn::Type::Slice(t),Ty::Slice(_, _))=>self.local_type(&t.elem)?==Ty::U8,
                _=>false,
            });
            if !valid {
                return Err("expected a shared str or byte slice annotation".into());
            }
        }
        self.positions.insert(self.locals.len() as u32, origin);
        self.bind_shared(pat, value, 1, code)?;
        Ok(true)
    }

    pub(super) fn text_span(&mut self, e: &E, mutable: bool, code: &mut Code) -> Res<Option<Span>> {
        let e = match e {
            E::MethodCall(m)
                if !mutable
                    && (m.method == "as_bytes" || m.method == "as_str")
                    && m.args.is_empty()
                    && m.turbofish.is_none() =>
            {
                strip(&m.receiver)
            }
            e => e,
        };
        if let E::Lit(syn::ExprLit {
            lit: syn::Lit::Str(s),
            ..
        }) = e
        {
            if mutable {
                return Err("a string literal does not give exclusive access".into());
            }
            // Literal pooling is unspecified. Each occurrence is a
            // separate symbolic origin, never an assumed shared address.
            let n = s.value().len() as u32;
            let slot = self.locals.len() as u32;
            self.locals.push(Ty::Text(n));
            return Ok(Some(Span {
                origin: self.origin(slot),
                ty: Ty::U8,
                len: num(n),
            }));
        }
        let (owner, at) = match e {
            E::Index(ix) => (&*ix.expr, Some(strip(&ix.index))),
            _ => (e, None),
        };
        let Some(slot) = self.named_text(owner) else {
            return Ok(None);
        };
        self.available(slot)?;
        if mutable {
            if self.locals[slot as usize] != Ty::OwnedText {
                self.mutable_text(slot)?;
            }
            self.writable(owner)?;
        }
        if let Some(index) = at {
            let E::Range(range) = index else {
                return Err("select str by a byte range".into());
            };
            return Ok(Some(self.text_position_window(slot, range, code)?.0));
        }
        let bytes = self.text_position_data(slot)?;
        Ok(Some(Span {
            origin: self.origin(slot),
            ty: Ty::U8,
            len: arrays::len(&bytes),
        }))
    }
}
