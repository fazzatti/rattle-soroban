//! Resolve ordinary Rust conversion syntax only for SDK receivers. Leave
//! unrelated types and their own implementations to the normal resolver.
use super::*;
use syn::{GenericArgument, PathArguments, Type};

impl Scope<'_> {
    fn conversion_type(&self, t: &Type, source: bool, source_hash: &mut bool) -> Option<Ty> {
        let t = match t {
            Type::Reference(r) if source && r.mutability.is_none() => &r.elem,
            other => other,
        };
        if source && parse::digest_annotation(t, &self.defs.names) {
            *source_hash = true;
            return Some(Ty::BytesN(32));
        }
        self.defs.names.parse(t).ok().map(|t| t.local(self.defs))
    }

    fn sdk_request<'a>(&self, e: &'a E, hint: Option<&Ty>) -> Option<Request<'a>> {
        let mut borrowed = false;
        let mut source_hash = false;
        let (from, fallible, arg, owner, param) = match e {
            E::MethodCall(m) if m.turbofish.is_none() && m.args.is_empty() => {
                if m.method != "into" && m.method != "try_into" {
                    return None;
                }
                (false, m.method == "try_into", &*m.receiver, None, None)
            }
            E::Call(c) if c.args.len() == 1 => {
                let E::Path(p) = &*c.func else { return None };
                let segments = &p.path.segments;
                let method = segments.last()?;
                let (name, from, fallible) = match method.ident.to_string().as_str() {
                    "from" => ("From", true, false),
                    "into" => ("Into", false, false),
                    "try_from" => ("TryFrom", true, true),
                    "try_into" => ("TryInto", false, true),
                    _ => return None,
                };
                if !method.arguments.is_none() {
                    return None;
                }
                let mut owner_ty = None;
                let mut param = None;
                if let Some(q) = &p.qself {
                    borrowed = !from && matches!(&*q.ty, Type::Reference(_));
                    owner_ty = Some(self.conversion_type(&q.ty, !from, &mut source_hash)?);
                }
                if segments.len() == 2 && segments[0].ident == name {
                    match &segments[0].arguments {
                        PathArguments::None => {}
                        PathArguments::AngleBracketed(g) if g.args.len() == 1 => {
                            let GenericArgument::Type(ty) = &g.args[0] else {
                                return None;
                            };
                            if !matches!(ty, Type::Infer(_)) {
                                borrowed |= from && matches!(ty, Type::Reference(_));
                                param = Some(self.conversion_type(ty, from, &mut source_hash)?);
                            }
                        }
                        _ => return None,
                    }
                } else if owner_ty.is_none() && segments.len() >= 2 {
                    let ty = self.conversion_type(&owner(&p.path), !from, &mut source_hash)?;
                    if ty.data_name().is_some_and(|n| {
                        self.defs
                            .inherent
                            .get(&method.ident.to_string())
                            .is_some_and(|f| f.contains_key(n))
                    }) {
                        return None;
                    }
                    owner_ty = Some(ty);
                } else if segments.len() != 1 || owner_ty.is_none() {
                    return None;
                }
                (from, fallible, &c.args[0], owner_ty, param)
            }
            _ => return None,
        };
        let (target, source) = if from { (owner, param) } else { (param, owner) };
        let target = target.or_else(|| {
            let hint = hint?;
            if fallible {
                outcomes::parts(hint)
                    .filter(|(_, err)| err.is_some())
                    .map(|(t, _)| t.clone())
            } else {
                Some(hint.clone())
            }
        })?;
        Some(Request {
            arg,
            source,
            source_hash,
            target,
            fallible,
            from,
            borrowed,
        })
    }

    pub(in super::super) fn sdk_trait_conversion(
        &mut self,
        e: &E,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        if let Some(owner) = self.sdk_word_view(e, false) {
            return self.expr(owner, Some(&Ty::Val)).map(Some);
        }
        let Some(mut req) = self.sdk_request(e, hint) else {
            return Ok(None);
        };
        if let Ty::Curve(kind) = req.target {
            // From<U256> delegates to the existing SDK constructor. This
            // preserves its behavior and evaluates the operand only once.
            if kind.wire() == Ty::U256 {
                if req.borrowed
                    || self.reference_depth(req.arg) != 0
                    || !matches!(req.source, None | Some(Ty::U256))
                {
                    return Err(format!("{kind:?}::from expects an owned U256"));
                }
                let value = self.wrapper(kind, "from_u256", vec![req.arg])?;
                return Ok(Some(infallible(value, req.fallible)));
            }
        }
        if matches!(
            req.target,
            Ty::Val | Ty::MuxedAddress | Ty::U256 | Ty::I256 | Ty::Timepoint | Ty::Duration
        ) {
            return self.handle_conversion(req).map(Some);
        }
        // A bare BytesN owner can take its width from a fixed annotation.
        // With no annotation, the wrapper itself supplies its only width.
        let bare = matches!(&req.target, Ty::Named(name) if name == "BytesN"
            && !self.defs.types.contains_key(name));
        if bare {
            if let Some(hint) = hint {
                let fixed = if req.fallible {
                    match outcomes::parts(hint) {
                        Some((fixed @ Ty::BytesN(_), Some(_))) => fixed,
                        _ => {
                            return Err(
                                "BytesN::try_from needs a Result<BytesN<N>, _> target".into()
                            )
                        }
                    }
                } else if matches!(hint, Ty::BytesN(_)) {
                    hint
                } else {
                    return Err("BytesN::from needs a BytesN<N> target".into());
                };
                req.target = fixed.clone();
            }
        }
        if bare
            || matches!(&req.target, Ty::Bytes | Ty::String | Ty::BytesN(_))
            || matches!(&req.target, Ty::Array(t, _) if **t == Ty::U8)
        {
            return self.bytes_conversion(req).map(Some);
        }
        if matches!(
            req.target,
            Ty::InvokeError | Ty::CodecError | CONVERSION_ERROR
        ) || req.target.contract_error(self.defs)
        {
            return self.contract_error_conversion(req).map(Some);
        }
        Ok(None)
    }

    // Rust's From implementations are narrower than IntoVal. In particular
    // the SDK accepts an owned collection here, but no borrowed collection.
    fn handle_conversion(&mut self, req: Request<'_>) -> Res<Expr> {
        let value = self.expression(req.arg, req.source.as_ref())?;
        if req.source_hash || self.is_digest(&value) {
            return Err("use Hash::to_val or IntoVal for a digest's SDK word".into());
        }
        if let Some(source) = &req.source {
            if *source != value.ty {
                return Err(format!("expected {source:?}, got {:?}", value.ty));
            }
        }
        let depth = self.reference_depth(req.arg);
        if matches!(
            req.target,
            Ty::U256 | Ty::I256 | Ty::Timepoint | Ty::Duration
        ) {
            if value.ty != req.target || depth > 1 {
                return Err(format!(
                    "expected {:?} or a shared reference to it",
                    req.target
                ));
            }
            // SDK numeric wrappers clone their environment and value. The
            // guest has one environment and can reuse the same Val word.
            return Ok(infallible(value, req.fallible));
        }
        if value.ty == Ty::ScError && req.target == Ty::Val && depth <= 1 {
            if req.source.is_some() && req.borrowed != (depth == 1) {
                return Err("expected an owned ScError or &ScError matching From".into());
            }
            return Ok(infallible(
                value.array_view(Ty::Error).expect(&Ty::Val)?,
                req.fallible,
            ));
        }
        let supported = match (&value.ty, &req.target, depth) {
            (Ty::Address | Ty::MuxedAddress, Ty::MuxedAddress, 0 | 1) => true,
            (Ty::Void | Ty::Error, Ty::Val, 0 | 1) => true,
            (Ty::I32 | Ty::U32, Ty::Val, 0 | 1) => !self.pointer_source(req.arg),
            (
                Ty::Bool
                | Ty::Val
                | Ty::Bytes
                | Ty::BytesN(_)
                | Ty::String
                | Ty::Vec(_)
                | Ty::Map(..),
                Ty::Val,
                0,
            ) => true,
            _ => false,
        };
        if !supported {
            let help = if req.target == Ty::MuxedAddress {
                "use MuxedAddress::from(&address) or MuxedAddress::from(&destination)"
            } else {
                "use Val::from(map) for an owned map, or encode a borrowed SDK value with into_val(&env)"
            };
            return Err(format!(
                "no From conversion from {}{:?} to {:?}. {help}",
                "&".repeat(depth),
                value.ty,
                req.target
            ));
        }
        Ok(infallible(value.expect(&req.target)?, req.fallible))
    }

    // The result of unwrap or ok can resolve the conversion's target,
    // including a fixed width or a specific derived contract error enum.
    pub(in super::super) fn extracted_sdk_conversion(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(ty) = hint else { return Ok(None) };
        let method = m.method.to_string();
        let item = match method.as_str() {
            "unwrap" | "expect" | "unwrap_or" => ty,
            "ok" => {
                let Some((ok, _)) = outcomes::parts(ty) else {
                    return Ok(None);
                };
                ok
            }
            _ => return Ok(None),
        };
        if !(matches!(
            *item,
            Ty::BytesN(_)
                | Ty::Bytes
                | Ty::Curve(_)
                | Ty::Val
                | Ty::MuxedAddress
                | Ty::U256
                | Ty::I256
                | Ty::Timepoint
                | Ty::Duration
                | Ty::Error
                | CONVERSION_ERROR
        ) || matches!(item, Ty::Array(t, _) if **t == Ty::U8)
            || matches!(item, Ty::Named(_)) && item.contract_error(self.defs))
        {
            return Ok(None);
        }
        let inner = borrows::strip(&m.receiver);
        if !matches!(inner, E::MethodCall(call) if call.method == "try_into")
            && !matches!(inner, E::Call(call) if matches!(call.func.as_ref(), E::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "try_from" || s.ident == "try_into")))
        {
            return Ok(None);
        }
        let result = Ty::LocalResult(Box::new(item.clone()), Box::new(Ty::OpaqueError));
        let Some(value) = self.sdk_trait_conversion(inner, Some(&result))? else {
            return Ok(None);
        };
        self.method(value, &method, m.args.iter().collect(), hint)
            .map(Some)
    }
}
