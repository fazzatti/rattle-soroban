//! Evaluate the key once, load the previous value and invoke the callback
//! once. On Err its own effects remain, but try_update skips the final set.
use super::*;

impl Key {
    fn capture(&mut self, scope: &mut Scope<'_>, code: &mut Code) {
        code.append(&mut self.code);
        let start = scope.locals.len() as u32;
        let end = start + self.types.len() as u32;
        scope.locals.extend(self.types.iter().cloned());
        code.extend((start..end).rev().map(Step::Set));
        self.code.extend((start..end).map(Step::Get));
    }
}

impl Scope<'_> {
    // A return-position Err(Failure::Case) fixes E without executing the
    // callback. Exclude intermediate results and nested closures. Actual
    // lowering still checks every arm against the inferred type.
    fn callback_error(&self, callback: &E) -> Option<Ty> {
        fn block(defs: &Defs, b: &syn::Block, tail: bool) -> Option<Ty> {
            for (i, stmt) in b.stmts.iter().enumerate() {
                if let syn::Stmt::Expr(e, semi) = stmt {
                    let last = tail && semi.is_none() && i + 1 == b.stmts.len();
                    if let Some(t) = infer(defs, e, last) {
                        return Some(t);
                    }
                }
            }
            None
        }
        fn infer(defs: &Defs, expr: &E, tail: bool) -> Option<Ty> {
            match borrows::strip(expr) {
                E::Return(r) => infer(defs, r.expr.as_deref()?, true),
                E::Block(b) => block(defs, &b.block, tail),
                E::If(i) => block(defs, &i.then_branch, tail)
                    .or_else(|| infer(defs, &i.else_branch.as_ref()?.1, tail)),
                E::Match(m) => m.arms.iter().find_map(|arm| infer(defs, &arm.body, tail)),
                E::Call(c)
                    if tail
                        && c.args.len() == 1
                        && outcomes::variant(&path(&c.func).ok()?) == Some("Err") =>
                {
                    let item = path(borrows::strip(&c.args[0])).ok()?;
                    let (ty, case) = item.split_once("::")?;
                    if matches!(defs.types.get(ty), Some(Data::Enum(cases, true)) if cases.contains_key(case))
                    {
                        return Some(Ty::Named(ty.into()));
                    }
                    None
                }
                _ => None,
            }
        }
        let bound = self.captured(callback);
        let f = if let E::Closure(f) = callback {
            f
        } else {
            bound.as_deref()?.syntax()
        };
        infer(self.defs, &f.body, true)
    }

    // Inspect declarations only. Lowering a body here would spend an
    // FnOnce parameter or duplicate the effects of a captured environment.
    fn update_types(&self, callback: &E) -> Res<(Option<Ty>, Option<Ty>)> {
        let bound = self.captured(callback);
        let f = if let Some(f) = &bound {
            f.syntax()
        } else if let E::Closure(f) = callback {
            f
        } else {
            let (name, sig) = self.callback_function(callback)?;
            if self.names.contains_key(name)
                && matches!(callback, E::Path(p) if p.path.is_ident(name))
            {
                return Err(format!("local {name} is not a storage callback"));
            }
            if sig.borrows_input || sig.args.len() != 1 {
                return Err("a storage callback takes one Option<T> by value".into());
            }
            return Ok((Some(sig.args[0].1.clone()), Some(sig.ret.clone())));
        };
        if f.asyncness.is_some()
            || f.constness.is_some()
            || f.movability.is_some()
            || f.lifetimes.is_some()
            || f.inputs.len() != 1
        {
            return Err("the update closure takes one Option<T> parameter".into());
        }
        if let Some((mut inputs, output)) = bound.as_deref().and_then(closures::Bound::inferred) {
            return Ok((inputs.pop(), Some(output)));
        }
        let input = match &f.inputs[0] {
            syn::Pat::Type(p) => Some(self.local_type(&p.ty)?),
            _ => None,
        };
        let returned = match &f.output {
            syn::ReturnType::Type(_, t) => Some(self.local_type(t)?),
            _ => None,
        };
        Ok((input, returned))
    }

    pub(super) fn update(
        &mut self,
        domain: Store,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let fallible = m.method == "try_update";
        count(&m.method.to_string(), m.args.len(), 2)?;
        let callback = borrows::strip(&m.args[1]);
        let (input, returned) = self.update_types(callback)?;
        let declared = match input.as_ref() {
            Some(Ty::Option(t) | Ty::LocalOption(t)) => Some(self.storage_local(t)),
            Some(_) => return Err("the update argument must be an Option<T>".into()),
            None => None,
        };
        let types = type_args(m, &self.defs.names)?;
        let explicit = types.value.map(|t| t.local(self.defs));
        let output = returned.as_ref().or(hint);
        let (success, error) = match (output, fallible) {
            (Some(Ty::Result(v, e) | Ty::LocalResult(v, e)), true) => (Some(&**v), Some(&**e)),
            (t, false) => (t, None),
            _ => (None, None),
        };
        let mut key = self.storage_key(domain, &m.args[0], types.key.as_ref())?;
        let id = key.id(domain);
        let value = declared
            .or_else(|| explicit.clone())
            .or_else(|| success.map(|t| self.storage_local(t)))
            .or_else(|| {
                self.schema
                    .typed
                    .get(&id)
                    .map(|s| self.storage_local(&self.schema.entries[s].value))
            })
            .ok_or("annotate the update closure, for example |entry: Option<u32>|")?;
        if explicit.as_ref().is_some_and(|t| t != &value) {
            return Err(if fallible {
                "try_update must return the stored type on success"
            } else {
                "update must return the stored type"
            }
            .into());
        }
        let ret = if fallible {
            let error = types
                .error
                .map(|e| e.local(self.defs))
                .or_else(|| error.filter(|e| **e != Ty::OpaqueError).cloned())
                .or_else(|| self.callback_error(callback))
                .ok_or("specify the Result<T, E> returned by try_update")?;
            value.clone().outcome(Some(&error), self.defs)
        } else {
            value.clone()
        };
        if returned.is_some_and(|t| t != ret) {
            return Err(if fallible {
                "try_update must return the stored type and the requested error type"
            } else {
                "update must return the stored type"
            }
            .into());
        }
        ret.valid(self.defs)?;
        let optional = value.clone().optional();
        optional.valid(self.defs)?;
        let wire = self
            .storage_carrier(domain, &value)
            .unwrap_or_else(|| value.clone());
        let id = self.schema.declare(domain, &key, Some(&wire))?;
        let mut code = vec![];
        key.capture(self, &mut code);
        let old = key
            .clone()
            .call(id.clone(), "lookup", vec![], wire.clone().optional());
        // An already matching private signature can consume this checked
        // lookup directly. An inline closure may need local payload tags.
        let old = if input.as_ref() == Some(&old.ty) {
            old
        } else {
            self.decode_lookup(old, &wire, &value)?
        };
        let next = self.callback(callback, vec![old], false, Some(&ret))?;
        // Save the local callback result before serializing a copy for
        // the ledger. Returning the encoded value would lose its flags.
        let next = self.save(next, &mut code);
        if fallible {
            code.extend(outcomes::present(&next).code);
            let inner = outcomes::get(&next, &value);
            let stored = self.storage_payload(inner, &wire)?;
            let write = key.call(id, "set", vec![stored], Ty::Void);
            code.push(Step::If(write.code, Expr::void().code));
        } else {
            let stored = self.storage_payload(next.clone(), &wire)?;
            code.extend(key.call(id, "set", vec![stored], Ty::Void).code)
        }
        code.push(Step::Drop);
        code.extend(next.code);
        Ok(Expr { ty: ret, code })
    }
}
