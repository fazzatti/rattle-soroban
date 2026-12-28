//! Box conversions use the caller's requested destination. Distinguish
//! borrowed slice copies from owned transfers, and preserve the failed
//! allocation itself when a fixed-size conversion rejects its length.
use super::*;
use slices::{compare, num};
use syn::{ExprCall, ExprMethodCall, Type};

pub(in crate::soroban::frontend) fn slice_type(ty: &Ty) -> bool {
    matches!(ty,Ty::Boxed(t) if matches!(t.as_ref(),Ty::Slice(_,u32::MAX)))
}

fn boxed_array(ty: &Ty) -> bool {
    matches!(ty,Ty::Boxed(t) if matches!(t.as_ref(),Ty::Array(..)))
}

fn success(ty: &Ty) -> Option<&Ty> {
    outcomes::parts(ty).and_then(|(t, err)| err.and_then(|_| boxed_array(t).then_some(t)))
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn boxed_slice_slot(&self, e: &E) -> Option<u32> {
        let slot = self.names.get(&path(strip(e)).ok()?)?.0;
        self.owns_boxed_slice(slot).then_some(slot)
    }

    pub(in crate::soroban::frontend) fn boxed_slice_input(&self, e: &E) -> bool {
        match strip(e) {
            E::MethodCall(m) if m.method == "clone" => self.boxed_slice_input(&m.receiver),
            E::MethodCall(m) => m.method == "into_boxed_slice" || m.method == "into_boxed_bytes",
            E::Call(c) => operation(c)
                .is_some_and(|(head, _)| matches!(pointee(head), Ok(Some(Type::Slice(_))))),
            _ => self.boxed_slice_slot(e).is_some(),
        }
    }

    fn make_slice_box(&mut self, source: &E, element: &Ty, unsize: bool) -> Res<Expr> {
        let src = strip(source);
        let src = if let E::Reference(r) = src {
            strip(&r.expr)
        } else {
            src
        };
        let borrowed = self.reference_depth(source) > 0 || matches!(strip(source), E::Reference(_));
        let expected = match src {
            E::Array(a) => Some(Ty::Array(Box::new(element.clone()), a.elems.len() as u32)),
            E::Repeat(r) => Some(Ty::Array(Box::new(element.clone()), unsigned(&r.len)?)),
            x if heap::unknown(x) => Some(heap::ty(element)),
            _ => None,
        };
        let input = if matches!(strip(source),E::Reference(r) if r.mutability.is_some()) {
            self.mutable_place(source)?.1
        } else {
            self.expr(source, expected.as_ref())?
        };
        let owned_slice = self.boxed_slice_input(source) || slice_type(&input.ty);
        if unsize && (borrowed || !matches!(input.ty, Ty::Array(..))) {
            return Err("coerce Box::new to a boxed slice only from an owned array".into());
        }
        let is_text = input.ty == Ty::BoxedText;
        let value = if slice_type(&input.ty) {
            contents(input)?
        } else {
            input
        };
        let transfer = match &value.ty {
            Ty::BoxedText if *element == Ty::U8 && !borrowed => true,
            Ty::Array(t, _) if **t == *element => false,
            Ty::HeapVec(t) if **t == *element && !borrowed => true,
            Ty::Slice(t, _) if **t == *element && (borrowed || owned_slice) => {
                owned_slice && !borrowed
            }
            _ => return Err("Box<[T]>::from needs a matching array, slice or owned Vec".into()),
        };
        if transfer {
            if is_text {
                self.consume_text(source)?;
            } else if let Some(&(slot, _)) = path(strip(source))
                .ok()
                .as_ref()
                .and_then(|name| self.names.get(name))
            {
                self.consume_allocation(slot)?;
            }
        }
        let target = Ty::Slice(Box::new(element.clone()), u32::MAX);
        Ok(wrap(value.array_view(target)))
    }

    fn box_from(&mut self, source: &E, target: &Ty) -> Res<Expr> {
        if target == &Ty::BoxedText {
            let text = self.expr(source, None)?;
            match text.ty {
                Ty::Text(_) => {}
                Ty::OwnedText | Ty::CowText | Ty::BoxedText => self.consume_text(source)?,
                _ => return Err("Box<str>::from expects UTF-8 text".into()),
            }
            return Ok(text.array_view(Ty::BoxedText));
        }
        let pointee = inner(target).unwrap();
        if let Ty::Slice(element, _) = pointee {
            return self.make_slice_box(source, element, false);
        }
        if self.receiver_type(source).as_ref() == Some(target) {
            return self.take_owned(source, Some(target));
        }
        if self.reference_depth(source) > 0 || matches!(strip(source), E::Reference(_)) {
            return Err("construct a sized Box from an owned value".into());
        }
        Ok(wrap(self.expr(source, Some(pointee))?))
    }

    fn fixed_box(&mut self, source: &E, target: &Ty) -> Res<Expr> {
        let (element, n) = inner(target)
            .and_then(Ty::array)
            .ok_or("use a fixed Box<[T; N]> conversion target")?;
        let hint = heap::unknown(source).then(|| heap::ty(element));
        let data = self.take_owned(source, hint.as_ref())?;
        let (value, error) = if slice_type(&data.ty) {
            let err = data.ty.clone();
            (contents(data)?, err)
        } else {
            let err = match &data.ty {
                Ty::HeapVec(_) => data.ty.clone(),
                Ty::Slice(..) if self.boxed_slice_input(source) => {
                    Ty::Boxed(Box::new(data.ty.clone()))
                }
                _ => {
                    return Err(
                        "try a fixed boxed array conversion from an owned Vec or Box<[T]>".into(),
                    )
                }
            };
            (data, err)
        };
        if value.ty.sequence().unwrap().0 != element {
            return Err("boxed array element type disagrees with its allocation".into());
        }
        let mut code = vec![];
        let capacity = self.capacity_origin(source, &value, self.locals.len() as u32);
        let input = self.save(value, &mut code);
        let matches = compare("==", arrays::len(&input), num(n));
        let result = Ty::LocalResult(Box::new(target.clone()), Box::new(error.clone()));
        let ok = outcomes::wrap(input.clone().array_view(target.clone()), &result);
        let err = outcomes::absent(Some(input.array_view(error)), &result);
        let conversion = expr::select(matches, ok, err);
        if capacity.is_some() {
            let slot = self.locals.len() as u32;
            let saved = self.save(conversion, &mut code);
            self.bind_capacity(slot, capacity, &mut code);
            return Ok(pattern::append(code, saved));
        }
        Ok(pattern::append(code, conversion))
    }

    pub(super) fn box_conversion_call(
        &mut self,
        c: &ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let E::Path(p) = strip(&c.func) else {
            return Ok(None);
        };
        let explicit = operation(c);
        let name = if let Some((_, method)) = explicit {
            if !method.arguments.is_none() {
                return Ok(None);
            }
            method.ident.to_string()
        } else {
            match path(&c.func).as_deref() {
                Ok("From::from" | "Into::into") => "from".into(),
                Ok("TryFrom::try_from" | "TryInto::try_into") => "try_from".into(),
                _ => return Ok(None),
            }
        };
        if !matches!(name.as_str(), "from" | "try_from" | "new" | "default") {
            return Ok(None);
        }
        if matches!(name.as_str(), "new" | "default")
            && explicit.is_some_and(|(head, _)| {
                !head.arguments.is_none() && !matches!(pointee(head), Ok(Some(Type::Slice(_))))
            })
        {
            return Ok(None);
        }
        let target = match explicit {
            Some((head, _)) if !head.arguments.is_none() => {
                let t = self.local_type(&conversions::owner(&p.path))?;
                t.valid(self.defs)?;
                t
            }
            _ if name == "try_from" => match hint.and_then(success) {
                Some(t) => t.clone(),
                None if explicit.is_some() => {
                    return Err("specify Box::<[T; N]> for this fallible conversion".into())
                }
                None => return Ok(None),
            },
            _ => match hint {
                Some(t @ (Ty::Boxed(_) | Ty::BoxedText)) => t.clone(),
                _ => return Ok(None),
            },
        };
        match name.as_str() {
            "from" => {
                count("Box::from", c.args.len(), 1)?;
                self.box_from(&c.args[0], &target).map(Some)
            }
            "try_from" => {
                count("Box::try_from", c.args.len(), 1)?;
                self.fixed_box(&c.args[0], &target).map(Some)
            }
            "new" if slice_type(&target) => {
                count("Box::new", c.args.len(), 1)?;
                if explicit.is_some_and(|(head, _)| !head.arguments.is_none()) {
                    return Err("allocate an array with Box::new or use Box::<[T]>::from".into());
                }
                let element = inner(&target).unwrap().sequence().unwrap().0;
                self.make_slice_box(&c.args[0], element, true).map(Some)
            }
            "default" if slice_type(&target) => {
                count("Box::default", c.args.len(), 0)?;
                let t = inner(&target).unwrap().sequence().unwrap().0;
                Ok(Some(heap::empty(t).array_view(target)))
            }
            _ => Ok(None),
        }
    }

    pub(in crate::soroban::frontend) fn box_conversion_method(
        &mut self,
        m: &ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        if m.turbofish.is_some() {
            return Ok(None);
        }
        let Some(hint) = hint else { return Ok(None) };
        if m.method == "into" {
            if matches!(hint, Ty::Boxed(_) | Ty::BoxedText) {
                count("into", m.args.len(), 0)?;
                return self.box_from(&m.receiver, hint).map(Some);
            }
            if let Ty::HeapVec(t) = hint {
                if self.boxed_slice_input(&m.receiver) {
                    count("into", m.args.len(), 0)?;
                    let value = self.take_owned(&m.receiver, None)?;
                    if target(&value.ty).sequence().map(|p| p.0) != Some(t.as_ref()) {
                        return Err("the target Vec must have the same element type".into());
                    }
                    return Ok(Some(value.array_view(hint.clone())));
                }
            }
        }
        if m.method == "try_into" {
            if let Some(ok) = success(hint) {
                count("try_into", m.args.len(), 0)?;
                return self.fixed_box(&m.receiver, ok).map(Some);
            }
        }
        if boxed_array(hint) && (m.method == "unwrap" || m.method == "expect") {
            if let E::MethodCall(inner) = strip(&m.receiver) {
                if inner.method == "try_into" && inner.turbofish.is_none() {
                    count("try_into", inner.args.len(), 0)?;
                    let value = self.fixed_box(&inner.receiver, hint)?;
                    return self
                        .method(
                            value,
                            &m.method.to_string(),
                            m.args.iter().collect(),
                            Some(hint),
                        )
                        .map(Some);
                }
            }
        }
        Ok(None)
    }
}
