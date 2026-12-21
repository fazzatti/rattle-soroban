//! Soroban collections are not homogeneous on the wire. Fallible operations
//! validate the selected value without turning a conversion error into a
//! guest trap. Missing elements and bad values have different SDK outcomes.
use super::*;
use calls::host_expr;
use expr::branch;

fn pair(flag: Expr, value: Expr, ok: Ty, err: Ty) -> Expr {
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
    Expr::call(Op::Field("1".into()), vec![v.clone()], ty.clone())
}

impl Scope<'_> {
    pub(super) fn local_method(
        &mut self,
        v: Expr,
        id: &str,
        args: Args,
        ok: &Ty,
        err: &Ty,
    ) -> Res<Expr> {
        let mut code = vec![];
        let value = self.save(v, &mut code);
        let flag = status(&value);
        let output = match (id, args.as_slice()) {
            ("is_ok", []) => flag,
            ("is_err", []) => self.arithmetic("==", flag, Expr::literal(Ty::Bool, 0))?,
            ("unwrap", []) | ("unwrap_err", []) => {
                let success = id == "unwrap";
                let test =
                    self.arithmetic("==", flag, Expr::literal(Ty::Bool, u8::from(success)))?;
                code.extend(Expr::call(Op::Assert, vec![test], Ty::Void).code);
                code.push(Step::Drop);
                if !success && *err == Ty::Void {
                    return Err("match Err(_) to handle a conversion error".into());
                }
                payload(&value, if success { ok } else { err })
            }
            ("unwrap_or", [other]) => {
                let fallback = self.expr(other, Some(ok))?;
                let fallback = self.save(fallback, &mut code);
                branch(flag, payload(&value, ok), fallback)?
            }
            _ => return Err(format!("unsupported operation {id} on a local SDK result")),
        };
        code.extend(output.code);
        Ok(Expr {
            ty: output.ty,
            code,
        })
    }

    // A successful invocation may still return the wrong type. Keep the
    // conversion result inside the invocation result, just like Env does.
    pub(super) fn typed_invocation(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        let fallible = m.method == "try_invoke_contract";
        let mut types = vec![];
        for arg in &m.turbofish.as_ref().unwrap().args {
            let syn::GenericArgument::Type(t) = arg else {
                return Err("provide result types for the contract invocation".into());
            };
            let ty = self.defs.names.parse(t)?;
            ty.valid(self.defs)?;
            types.push(ty);
        }
        let ty = match (fallible, types.as_slice()) {
            (true, [t, err]) if Ty::Result(Box::new(t.clone()), Box::new(err.clone())).valid(self.defs).is_ok() => t.clone(),
            (false, [t]) => t.clone(),
            _ => {
                return Err(
                    "use invoke_contract::<T> or try_invoke_contract::<T, E> with a contract error or soroban_sdk::Error"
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
            return Ok(call);
        }
        self.attempted(call, ty, types.pop().unwrap())
    }

    pub(super) fn attempted(&mut self, call: Expr, ty: Ty, error_ty: Ty) -> Res<Expr> {
        let mut code = vec![];
        let result = self.save(call, &mut code);
        let did_call = Expr::call(Op::IsSome, vec![result.clone()], Ty::Bool);
        let value = Expr::call(Op::Unwrap, vec![result.clone()], Ty::Val);
        let converted = self.try_value(value, ty, false)?;
        let error = Expr::call(Op::UnwrapError, vec![result], Ty::Error);
        // The error conversion must only execute on the failure branch.
        // A known contract code converts to E. Any other code remains
        // available as InvokeError::Contract, even if E has no such variant.
        let mut failure_code = vec![];
        let error = self.save(error, &mut failure_code);
        let accepted = if error_ty == Ty::Error {
            Expr::literal(Ty::Bool, 1)
        } else {
            let raw = Expr::call(Op::Convert, vec![error.clone()], Ty::Val);
            Expr::call(Op::Accepts(error_ty.clone()), vec![raw], Ty::Bool)
        };
        let failure = pair(accepted, error, error_ty, Ty::InvokeError);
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
        if checked && matches!(ty, Ty::Val | Ty::Void | Ty::Option(_)) {
            return Err(
                "checked extraction needs a type distinguishable from a missing value".into(),
            );
        }
        let mut code = vec![];
        let value = self.save(raw, &mut code);
        let test = Expr::call(Op::Accepts(ty.clone()), vec![value.clone()], Ty::Bool);
        let ok = if checked {
            Ty::Option(Box::new(ty))
        } else {
            ty
        };
        let result = pair(test, value, ok, Ty::Void);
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
        if let syn::Pat::Ident(i) = pat {
            if i.mutability.is_none() {
                let id = self.bind(&i.ident.to_string(), Ty::Bool, false)?;
                code.extend(test.code);
                code.push(Step::Set(id));
                let flag = Expr::one(Ty::Bool, Step::Get(id));
                self.iterator_results
                    .insert(id, pair(flag, payload, ty, Ty::Void));
                return Ok(());
            }
        }
        self.bind_value(pat, pair(test, payload, ty, Ty::Void), code)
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
                let key = self.expr(args[0], Some(k))?;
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
        let mut result = self.try_value(value, element.clone(), checked)?;
        if checked {
            let missing = pair(
                Expr::literal(Ty::Bool, 1),
                Expr::void(),
                Ty::Option(Box::new(element)),
                Ty::Void,
            );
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
        let mut valid = status(&saved);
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
