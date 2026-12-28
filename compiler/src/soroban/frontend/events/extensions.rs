//! A handwritten SDK method is a Rust function. Its owner may carry
//! private fields, which must never be interpreted as SDK Vals.
use super::*;
use specialize::Input;

impl Defs {
    // Check declarations even when neither method is called. ToXdr and
    // FromXdr have different blanket bounds, and an implementation in
    // just one direction never disqualifies the other.
    pub(in crate::soroban) fn validate_sdk_extensions(&self) -> Res<()> {
        for tr in ["ToXdr", "FromXdr", "SpecShakingMarker"] {
            if !self.names.sdk_extensions.contains(tr) {
                continue;
            }
            for name in self.names.local_traits[tr].keys() {
                let ty = self.names.record(name);
                let generated = matches!(ty, Ty::Named(_)) && self.types.contains_key(name);
                let conflict = match tr {
                    // A generic impl overlaps the SDK blanket as soon as
                    // one specialization has that direction of conversion.
                    "ToXdr" => {
                        generated
                            || self.val_encoder(&ty)
                            || self.has_generic_val_impl(name, "into_val")
                    }
                    "FromXdr" => {
                        generated
                            || self.val_decoder(&ty)
                            || self.has_generic_val_impl(name, "try_from_val")
                    }
                    _ => ty.contract_error(self),
                };
                if conflict {
                    return Err(format!("conflicting SDK implementation of {tr} for {name}"));
                }
                if tr == "ToXdr" && self.copy_codec(name) {
                    self.validate_copy_codec(&ty)?;
                }
            }
        }
        Ok(())
    }

    fn copy_codec(&self, name: &str) -> bool {
        self.copies.contains(name)
            && (self.names.local_records.contains(name) || self.local_enums.contains_key(name))
    }

    // A Copy annotation alone cannot justify moving out of a shared
    // reference. Inspect the concrete Rust fields, not the single SDK
    // word used to carry each of them. Visit shared layouts only once.
    fn validate_copy_codec(&self, owner: &Ty) -> Res<()> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![owner];
        while let Some(ty) = todo.pop() {
            match ty {
                Ty::LocalRecord(name) | Ty::LocalEnum(name)
                    if self.copy_codec(name) && self.names.record_clones.contains(name) =>
                {
                    if seen.insert(name) {
                        if let Some(layout) = self.local_enums.get(name) {
                            for case in layout.cases.values() {
                                for (_, field) in &case.fields {
                                    todo.push(field.value().ok_or("Copy excludes heap fields")?);
                                }
                            }
                        } else if let Some(Data::Struct(fields) | Data::TupleStruct(fields)) =
                            self.types.get(name)
                        {
                            todo.extend(fields.iter().map(|(_, field)| field));
                        } else {
                            return Err(format!(
                                "missing record layout for Copy ToXdr type {name}"
                            ));
                        }
                    }
                }
                Ty::Tuple(parts) => todo.extend(parts),
                Ty::Array(t, _)
                | Ty::Option(t)
                | Ty::LocalOption(t)
                | Ty::Wrapping(t)
                | Ty::Saturating(t)
                | Ty::NonZero(t) => todo.push(t),
                Ty::Result(t, e) | Ty::LocalResult(t, e) => {
                    todo.push(t);
                    todo.push(e);
                }
                Ty::Void | Ty::Bool | Ty::Char | Ty::Val | Ty::Error | Ty::Ordering => (),
                t if t.primitive() => (),
                _ => {
                    return Err(format!(
                        "a Copy ToXdr receiver needs Clone and Copy fields, got {ty:?}"
                    ))
                }
            }
        }
        Ok(())
    }

    pub(in crate::soroban::frontend) fn sdk_extension(&self, name: &str, ty: &Ty) -> bool {
        ty.data_name()
            .is_some_and(|owner| self.names.sdk_implementation(name, owner))
    }

    pub(in crate::soroban::frontend) fn sdk_explicit_method(
        &self,
        owner: &str,
        method: &str,
    ) -> bool {
        let tr = match method {
            "publish" | "topics" | "data" => "Event",
            "to_xdr" => "ToXdr",
            "from_xdr" => "FromXdr",
            _ => return false,
        };
        self.names.sdk_implementation(tr, owner)
    }

    fn event_marker(&self, ty: &Ty) -> Res<()> {
        if self.sdk_extension("SpecShakingMarker", ty) {
            Ok(())
        } else {
            Err("publishing an Event needs a SpecShakingMarker implementation".into())
        }
    }
}

impl Scope<'_> {
    // Resolve a previously checked concrete implementation. Pass the
    // original Rust value once. The implicit Env never crosses the ABI.
    pub(in crate::soroban::frontend) fn extension_body(
        &mut self,
        owner: &Ty,
        method: &str,
        input: Option<Expr>,
    ) -> Res<Expr> {
        let name = owner.data_name().unwrap();
        let key = &self.defs.inherent[method][name].key;
        if let Some(args) = owner.generic_args() {
            let mut path =
                syn::PathSegment::from(syn::Ident::new(name, proc_macro2::Span::call_site()));
            path.arguments = syn::PathArguments::AngleBracketed(generic::arguments(args));
            let args = input.iter().map(Input::Value).collect::<Vec<_>>();
            return self.generic_call(key, Some(&path), None, &args, None);
        }
        let sig = &self.defs.functions[key];
        let mut code = match input {
            Some(value) => self.coerce_presence(value, &sig.args[0].1)?.code,
            None => vec![],
        };
        code.push(Step::Invoke(key.clone()));
        Ok(Expr {
            ty: sig.ret.clone(),
            code,
        })
    }

    // Dot syntax has already selected an implementation. Do not treat
    // unrelated inherent and local trait methods with these names as SDK
    // methods. The marker condition applies even to an overridden publish.
    pub(in crate::soroban::frontend) fn check_extension_receiver(
        &self,
        m: &syn::ExprMethodCall,
        info: &parse::receivers::Method,
        ty: &Ty,
    ) -> Res<()> {
        if let Some(tr @ ("ToXdr" | "Event")) = info.trait_name.as_deref() {
            if self.defs.sdk_extension(tr, ty) {
                count(&m.method.to_string(), m.args.len(), 1)?;
                self.service_receiver("Env", &m.args[0])?;
                if tr == "ToXdr"
                    && self.reference_depth(&m.receiver) != 0
                    && !ty
                        .data_name()
                        .is_some_and(|name| self.defs.copy_codec(name))
                {
                    return Err("a handwritten ToXdr takes an owned value".into());
                }
                if m.method == "publish" {
                    self.defs.event_marker(ty)?;
                }
            }
        }
        Ok(())
    }

    fn handwritten_event(&mut self, arg: &E, expected: Option<&Ty>, publish: bool) -> Res<Expr> {
        if self.reference_depth(arg) == 0 {
            return Err("borrow the Event receiver".into());
        }
        let value = self.expr(arg, expected)?;
        if !self.defs.sdk_extension("Event", &value.ty) {
            return Err("expected a type implementing the SDK Event trait".into());
        }
        if publish {
            self.defs.event_marker(&value.ty)?;
        }
        Ok(value)
    }

    fn derived_receiver(&self, arg: &E) -> bool {
        self.inline_event(arg) || matches!(self.handle(arg), Some(Handle::Event(_)))
    }

    pub(super) fn extension_event_call(
        &mut self,
        call: &syn::ExprCall,
        p: &syn::ExprPath,
        id: &str,
        via_trait: bool,
    ) -> Res<Option<Expr>> {
        if !self.defs.names.sdk_extensions.contains("Event") {
            return Ok(None);
        }
        let parts = &p.path.segments;
        let declared = match &p.qself {
            Some(q)
                if (q.as_token.is_some() && via_trait)
                    || (q.as_token.is_none() && parts.len() == 1) =>
            {
                Some((*q.ty).clone())
            }
            None if via_trait => None,
            None if parts.len() == 2 => {
                let head = &parts[0];
                Some(syn::parse_quote!(#head))
            }
            _ => return Ok(None),
        };
        let expected = match declared {
            Some(ty) if !matches!(ty, syn::Type::Infer(_)) => {
                let Ok(owner) = self.local_type(&ty) else {
                    return Ok(None);
                };
                if !self.defs.sdk_extension("Event", &owner) {
                    return Ok(None);
                }
                Some(owner)
            }
            _ if call
                .args
                .first()
                .is_some_and(|arg| self.derived_receiver(arg)) =>
            {
                return Ok(None)
            }
            _ => None,
        };
        if !parts.last().unwrap().arguments.is_none()
            || (via_trait && !parts[0].arguments.is_none())
        {
            return Err("event methods take no generic arguments".into());
        }
        count(id, call.args.len(), 2)?;
        self.service_receiver("Env", &call.args[1])?;
        let value = self.handwritten_event(&call.args[0], expected.as_ref(), id == "publish")?;
        let owner = value.ty.clone();
        self.extension_body(&owner, id, Some(value)).map(Some)
    }

    pub(super) fn publish_extension(
        &mut self,
        arg: &E,
        declared: Option<&syn::Type>,
    ) -> Res<Option<Expr>> {
        if !self.defs.names.sdk_extensions.contains("Event") || self.derived_receiver(arg) {
            return Ok(None);
        }
        let expected = declared.map(|t| self.local_type(t)).transpose()?;
        let value = self.handwritten_event(arg, expected.as_ref(), true)?;
        let mut code = vec![];
        let event = self.save(value, &mut code);
        // Events::publish_event does not call an override of Event::publish.
        // The SDK runs the marker first, then topics, then data, even if
        // all three refer to the same storage entry.
        let marker = self.extension_body(&event.ty, "spec_shaking_marker", None)?;
        code.extend(marker.code);
        code.push(Step::Drop);
        let topics = self.extension_body(&event.ty, "topics", Some(event.clone()))?;
        let owner = event.ty.clone();
        let data = self.extension_body(&owner, "data", Some(event))?;
        let publish = Expr::call(Op::Publish, vec![topics, data], Ty::Void);
        Ok(Some(pattern::append(code, publish)))
    }
}
