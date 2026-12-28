//! Soroban collections are not homogeneous on the wire. Fallible operations
//! validate the selected value without turning a conversion error into a
//! guest trap. Missing elements and bad values have different SDK outcomes.
use super::*;
use calls::host_expr;
use conversions::CONVERSION_ERROR;
use expr::branch;

pub(super) fn pair(flag: Expr, value: Expr, ok: Ty, err: Ty) -> Expr {
    Expr::call(
        Op::Pack(vec![]),
        vec![flag, value],
        Ty::LocalResult(Box::new(ok), Box::new(err)),
    )
}

pub(super) fn status(v: &Expr) -> Expr {
    Expr::call(Op::Field("0".into()), vec![v.clone()], Ty::Bool)
}

pub(super) fn payload(v: &Expr, ty: &Ty) -> Expr {
    if *ty == CONVERSION_ERROR {
        // The private pair may carry the rejected host word (or a Map
        // entry) in its payload slot. A ConversionError is a unit struct.
        // Evaluate the producer but never decode the rejected payload.
        let mut code = v.code.clone();
        code.push(Step::Drop);
        return pattern::append(code, Expr::void().array_view(CONVERSION_ERROR));
    }
    Expr::call(Op::Field("1".into()), vec![v.clone()], ty.clone())
}

impl Scope<'_> {
    // A successful invocation may still return the wrong type. Keep the
    // conversion result inside the invocation result, just like Env does.
    pub(super) fn typed_invocation(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let fallible = m.method == "try_invoke_contract";
        // An annotation on the SDK's nested Result identifies T and E.
        // T::Error is determined by the decoder, never by the annotation.
        // Retain the raw call for untyped probes and for calls clauses.
        let inferred = if fallible {
            match hint {
                Some(Ty::LocalResult(ok, err)) => match (outcomes::parts(ok), outcomes::parts(err))
                {
                    (Some((item, Some(_))), Some((error, Some(Ty::InvokeError)))) => {
                        [Some(item), Some(error)]
                    }
                    _ => [None, None],
                },
                _ => [None, None],
            }
        } else {
            [hint, None]
        };
        let mut types = Vec::new();
        if let Some(g) = &m.turbofish {
            for arg in &g.args {
                let syn::GenericArgument::Type(t) = arg else {
                    return Err("provide result types for the contract invocation".into());
                };
                types.push(if matches!(t, syn::Type::Infer(_)) {
                    inferred
                        .get(types.len())
                        .copied()
                        .flatten()
                        .ok_or("provide result types for the contract invocation")?
                        .clone()
                } else {
                    self.defs.names.parse(t)?
                });
            }
        } else if let [Some(t), Some(e)] = inferred {
            types.extend([t.clone(), e.clone()]);
        } else {
            return Ok(None);
        }
        for (i, ty) in types.iter_mut().enumerate() {
            // E needs TryFrom<Error> and a failure convertible into
            // InvokeError. These SDK locals are never ABI parameters.
            if fallible && i == 1 {
                if matches!(&*ty, Ty::Named(name) if name=="InvokeError" && !self.defs.types.contains_key(name))
                {
                    *ty = Ty::InvokeError;
                }
                if matches!(*ty, Ty::InvokeError | CONVERSION_ERROR | Ty::CodecError) {
                    continue;
                }
            } else if i == 0 {
                // Inferred T can be a locally tagged Option or Result.
                // Start from its SDK type just like an explicit spelling.
                *ty = self.collection_type(ty);
            }
            ty.valid(self.defs)?;
            // T is decoded from an SDK Val. Its fixed byte arrays
            // are local even inside a page, tuple or sparse reply.
            if i != 0 {
                ty.require_abi_width()?;
            } else if !self.defs.guest_read(ty) {
                ty.sdk_member()?;
                ty.general_value()?;
            }
        }
        let ty = match (fallible, types.as_slice()) {
            (true, [t, Ty::InvokeError | Ty::Val | Ty::CodecError | Ty::ConversionError(types::ConversionKind::Sdk)]) => t.clone(),
            (true, [t, err]) if Ty::Result(Box::new(t.clone()), Box::new(err.clone())).valid(self.defs).is_ok() => t.clone(),
            (false, [t]) => t.clone(),
            _ => {
                return Err(
                    "use invoke_contract::<T> or try_invoke_contract::<T, E> with a contract error, soroban_sdk::Error, InvokeError, Val, ConversionError or xdr::Error"
                        .into(),
                )
            }
        };
        let call = self.call(
            &format!("env::{}", m.method),
            m.args.iter().collect(),
            Some(&ty),
        )?;
        if !fallible || self.spec {
            return Ok(Some(call));
        }
        self.attempted(call, ty, types.pop().unwrap()).map(Some)
    }

    pub(super) fn attempted(&mut self, call: Expr, ty: Ty, error_ty: Ty) -> Res<Expr> {
        let mut code = vec![];
        let result = self.save(call, &mut code);
        let did_call = Expr::call(Op::IsSome, vec![result.clone()], Ty::Bool);
        let value = Expr::call(Op::Unwrap, vec![result.clone()], Ty::Val);
        let converted = self.convert_sdk(value, ty, true)?;
        let error = Expr::call(Op::UnwrapError, vec![result], Ty::Error);
        // The error conversion must only execute on the failure branch.
        // A known contract code converts to E. Any other code remains
        // available as InvokeError::Contract, even if E has no such variant.
        let mut failure_code = vec![];
        let error = self.save(error, &mut failure_code);
        let accepted = if matches!(
            error_ty,
            Ty::Error | Ty::InvokeError | Ty::Val | CONVERSION_ERROR | Ty::CodecError
        ) {
            Expr::literal(Ty::Bool, 1)
        } else {
            let raw = Expr::call(Op::Convert, vec![error.clone()], Ty::Val);
            Expr::call(Op::Accepts(error_ty.clone()), vec![raw], Ty::Bool)
        };
        // From<Error> for Val preserves the exact word, including host
        // failures. The two marker conversions forget its category and code.
        // Only InvokeError and the fallback for a derived error classify
        // non-contract failures as Abort.
        let word = match error_ty {
            Ty::Error => error,
            Ty::Val => error.expect(&Ty::Val)?,
            CONVERSION_ERROR => Expr::void().array_view(CONVERSION_ERROR),
            Ty::CodecError => Expr::literal(Ty::U32, 1).array_view(Ty::CodecError),
            _ => Self::invoke_error(error),
        };
        let failure = pair(accepted, word, error_ty, Ty::InvokeError);
        failure_code.extend(failure.code);
        let failure = Expr {
            ty: failure.ty,
            code: failure_code,
        };
        let ok = converted.ty.clone();
        let err = failure.ty.clone();
        let yes = pair(
            Expr::literal(Ty::Bool, 1),
            converted,
            ok.clone(),
            err.clone(),
        );
        let no = pair(Expr::literal(Ty::Bool, 0), failure, ok, err);
        let output = branch(did_call, yes, no)?;
        code.extend(output.code);
        Ok(Expr {
            ty: output.ty,
            code,
        })
    }

    pub(super) fn try_value(&mut self, raw: Expr, ty: Ty, checked: bool) -> Res<Expr> {
        if self.defs.guest_item(&ty) {
            return self.try_guest_value(raw, ty, checked);
        }
        if conversions::sdk_error(&ty) {
            return self.try_with_error(raw, ty, checked);
        }
        let mut code = vec![];
        let value = self.save(raw, &mut code);
        let test = Expr::call(Op::Accepts(ty.clone()), vec![value.clone()], Ty::Bool);
        let ok = if checked { ty.optional() } else { ty };
        // Decode an ambiguous typed payload only on the successful arm.
        // In particular the proof model must not reinterpret an arbitrary
        // raw Val as the decoded integer behind a nested Option.
        if checked {
            if let Ty::LocalOption(item) = &ok {
                if **item == Ty::Val {
                    let present = outcomes::wrap(value, &ok);
                    return Ok(pattern::append(
                        code,
                        pair(test, present, ok, CONVERSION_ERROR),
                    ));
                }
                let decoded = Expr::call(Op::Convert, vec![value], *item.clone());
                let result = Ty::LocalResult(Box::new(ok.clone()), Box::new(CONVERSION_ERROR));
                let present = outcomes::wrap(outcomes::wrap(decoded, &ok), &result);
                let failed = outcomes::absent(None, &result);
                return Ok(pattern::append(code, expr::select(test, present, failed)));
            }
        }
        let result = pair(test, value, ok, CONVERSION_ERROR);
        code.extend(result.code);
        Ok(Expr {
            ty: result.ty,
            code,
        })
    }

    // Keep the conversion flag in a Wasm local. The result and any map
    // tuple are materialized only if the body actually consumes the payload.
    // Fetch each key/value once, even when the body only inspects is_err().
    pub(super) fn bind_try_item(
        &mut self,
        pat: &syn::Pat,
        v: Expr,
        index: Expr,
        code: &mut Code,
    ) -> Res<()> {
        if self.defs.guest_collection(&v.ty).is_some()
            || matches!(&v.ty, Ty::Vec(t) if conversions::sdk_error(t))
        {
            let item = self.try_item(v, index, code)?;
            return self.bind_value(pat, item, code);
        }
        let (test, payload, ty) = self.try_parts(v, index, code)?;
        if let syn::Pat::Ident(i) = pat {
            if i.mutability.is_none() {
                let id = self.bind(&i.ident.to_string(), Ty::Bool, false)?;
                code.extend(test.code);
                code.push(Step::Set(id));
                let flag = Expr::one(Ty::Bool, Step::Get(id));
                self.iterator_results
                    .insert(id, pair(flag, payload, ty, CONVERSION_ERROR));
                return Ok(());
            }
        }
        self.bind_value(pat, pair(test, payload, ty, CONVERSION_ERROR), code)
    }

    pub(super) fn try_item(&mut self, v: Expr, index: Expr, code: &mut Code) -> Res<Expr> {
        // Save private decoder effects even if the pattern ignores the
        // item. VecTryIter forwards T::Error. MapTryIter normalizes errors
        // in either coordinate to ConversionError after decoding in order.
        match &v.ty {
            Ty::Vec(t) if self.defs.guest_item(t) => {
                let ty = *t.clone();
                let raw = host_expr("vec_get", vec![v, index], Ty::Val);
                let item = self.try_guest_value(raw, ty, false)?;
                Ok(self.save(item, code))
            }
            Ty::Map(k, t) if self.defs.guest_item(k) || self.defs.guest_item(t) => {
                let entry = self.try_guest_entry(v.clone(), index, code, k, t)?;
                Ok(self.save(entry, code))
            }
            Ty::Vec(t) if conversions::sdk_error(t) => {
                let ty = *t.clone();
                let value = self.save(host_expr("vec_get", vec![v, index], Ty::Val), code);
                self.try_with_error(value, ty, false)
            }
            _ => {
                let (test, payload, ty) = self.try_parts(v, index, code)?;
                Ok(pair(test, payload, ty, CONVERSION_ERROR))
            }
        }
    }

    fn try_parts(&mut self, v: Expr, index: Expr, code: &mut Code) -> Res<(Expr, Expr, Ty)> {
        let accepts =
            |v: &Expr, ty: &Ty| Expr::call(Op::Accepts(ty.clone()), vec![v.clone()], Ty::Bool);
        let (test, payload, ty) = match &v.ty {
            Ty::Vec(t) => {
                let ty = *t.clone();
                let val = self.save(host_expr("vec_get", vec![v, index], Ty::Val), code);
                (accepts(&val, &ty), val, ty)
            }
            Ty::Map(k, t) => {
                let ty = Ty::Tuple(vec![*k.clone(), *t.clone()]);
                let key = self.save(
                    host_expr("map_key_by_pos", vec![v.clone(), index.clone()], Ty::Val),
                    code,
                );
                let val = self.save(
                    host_expr("map_val_by_pos", vec![v.clone(), index], Ty::Val),
                    code,
                );
                let test = self.arithmetic("&&", accepts(&key, k), accepts(&val, t))?;
                let tuple = Expr::call(
                    Op::Pack(vec![]),
                    vec![key, val],
                    Ty::Tuple(vec![Ty::Val, Ty::Val]),
                );
                (test, tuple, ty)
            }
            _ => return Err("fallible iteration requires a vector or map".into()),
        };
        Ok((test, payload, ty))
    }

    pub(super) fn try_lookup(&mut self, input: Expr, id: &str, args: Args) -> Res<Expr> {
        let mut code = vec![];
        let v = self.save(input, &mut code);
        let method = id.strip_suffix("_unchecked").unwrap_or(id);
        let checked = method == id;
        let (value, element, present) = match (&v.ty, method) {
            (Ty::Vec(t), "try_first" | "try_last" | "try_get") => {
                count(id, args.len(), usize::from(method == "try_get"))?;
                let mut params = vec![v.clone()];
                let (host, index) = if let Some(i) = args.first() {
                    let key = self.expr(i, Some(&Ty::U32))?;
                    let key = self.save(key, &mut code);
                    params.push(key.clone());
                    ("vec_get", key)
                } else {
                    (
                        if method == "try_first" {
                            "vec_front"
                        } else {
                            "vec_back"
                        },
                        Expr::literal(Ty::U32, 0),
                    )
                };
                let len = host_expr("vec_len", vec![v.clone()], Ty::U32);
                (
                    host_expr(host, params, Ty::Val),
                    *t.clone(),
                    self.arithmetic("<", index, len)?,
                )
            }
            (Ty::Map(k, t), "try_get") => {
                count(id, args.len(), 1)?;
                let key = self.collection_arg(args[0], k)?;
                let key = self.save(key, &mut code);
                let params = vec![v.clone(), key];
                (
                    host_expr("map_get", params.clone(), Ty::Val),
                    *t.clone(),
                    host_expr("map_has", params, Ty::Bool),
                )
            }
            _ => return Err(format!("unsupported lookup {id}")),
        };
        let mut result = self.try_value(value, element, checked)?;
        if checked {
            let (optional, _) = outcomes::parts(&result.ty).unwrap();
            let missing = outcomes::wrap(outcomes::absent(None, optional), &result.ty);
            result = branch(present, result, missing)?;
        }
        code.extend(result.code);
        Ok(Expr {
            ty: result.ty,
            code,
        })
    }

    pub(super) fn try_pop(&mut self, v: Expr, index: u32, id: &str) -> Res<Expr> {
        let front = id.starts_with("try_pop_front");
        let pop = if front { "pop_front" } else { "pop_back" };
        let lookup = id.replace("pop_front", "first").replace("pop_back", "last");
        let item = self.try_lookup(v.clone(), &lookup, vec![])?;
        let mut code = vec![];
        let saved = self.save(item, &mut code);
        let mut valid = outcomes::present(&saved);
        if !id.ends_with("_unchecked") {
            let len = host_expr("vec_len", vec![v.clone()], Ty::U32);
            let present = self.arithmetic(">", len, Expr::literal(Ty::U32, 0))?;
            valid = self.arithmetic("&&", valid, present)?;
        }
        let updated = self.method(v.clone(), pop, vec![], None)?;
        code.extend(branch(valid, updated, v)?.code);
        code.push(Step::Set(index));
        code.extend(saved.code);
        Ok(Expr { ty: saved.ty, code })
    }

    pub(super) fn search(&mut self, v: Expr, value: Expr) -> Res<Expr> {
        let mut code = vec![];
        let packed = host_expr("vec_binary_search", vec![v, value], Ty::U64);
        let result = self.save(packed, &mut code);
        let high = self.arithmetic(">>", result.clone(), Expr::literal(Ty::U32, 32))?;
        let found = self.arithmetic("==", high, Expr::literal(Ty::U64, 1))?;
        let low = Expr::call(Op::IntCast, vec![result], Ty::U32);
        let out = pair(found, low, Ty::U32, Ty::U32);
        code.extend(out.code);
        Ok(Expr { ty: out.ty, code })
    }
}
