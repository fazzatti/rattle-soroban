//! Recognize SDK handles at compile time. Only a client carries a runtime
//! value (the target address). No synthetic Env parameter crosses the ABI.
use super::*;
use quote::ToTokens;
use storage::Store;

#[derive(Clone)]
pub(super) enum Handle {
    Env,
    Storage,
    Domain(Store),
    Service(&'static str),
    Client(String, Expr),
    Deploy(Expr, Option<Expr>),
}

impl Scope<'_> {
    pub(super) fn handle(&self, e: &E) -> Option<Handle> {
        use Handle::*;
        match e {
            E::Reference(r) if r.mutability.is_none() => self.handle(&r.expr),
            E::Paren(p) => self.handle(&p.expr),
            E::MethodCall(m) if m.args.is_empty() && m.turbofish.is_none() => {
                // Local SDK values carry the current environment. Only
                // borrow a plain local here so no receiver effects are lost.
                if m.method == "env" {
                    if let Some(&(i, _)) = path(&m.receiver).ok().and_then(|id| self.names.get(&id))
                    {
                        if matches!(
                            self.locals[i as usize],
                            Ty::Address
                                | Ty::Curve(_)
                                | Ty::MuxedAddress
                                | Ty::Bytes
                                | Ty::BytesN(_)
                                | Ty::String
                                | Ty::Vec(_)
                                | Ty::Map(..)
                                | Ty::Timepoint
                                | Ty::Duration
                                | Ty::U256
                                | Ty::I256
                        ) {
                            return Some(Env);
                        }
                    }
                }
                let handle = self.handle(&m.receiver)?;
                match (handle, m.method.to_string().as_str()) {
                    (h, "clone") => Some(h),
                    (
                        Service("crypto" | "bls12_381" | "bn254" | "deployer" | "prng")
                        | Domain(Store::ExecutableRefs),
                        "env",
                    ) => Some(Env),
                    (Env, "storage") => Some(Storage),
                    (Env, "executable_refs") => Some(Domain(Store::ExecutableRefs)),
                    (Env, "events") => Some(Service("events")),
                    (Env, "logs") => Some(Service("logs")),
                    (Env, "custom_account") => Some(Service("custom_account")),
                    (Env, "ledger") => Some(Service("ledger")),
                    (Env, "crypto") => Some(Service("crypto")),
                    (Service("crypto"), "bn254") => Some(Service("bn254")),
                    (Service("crypto"), "bls12_381") => Some(Service("bls12_381")),
                    (Env, "deployer") => Some(Service("deployer")),
                    (Env, "prng") => Some(Service("prng")),
                    (Storage, "instance") => Some(Domain(Store::Instance)),
                    (Storage, "persistent") => Some(Domain(Store::Persistent)),
                    (Storage, "temporary") => Some(Domain(Store::Temporary)),
                    _ => None,
                }
            }
            _ => {
                let id = path(e).ok()?;
                if Some(id.as_str()) == self.env {
                    Some(Env)
                } else {
                    self.handles.get(&id).cloned()
                }
            }
        }
    }

    pub(super) fn is_env(&self, e: &E) -> bool {
        matches!(self.handle(e), Some(Handle::Env))
    }

    pub(super) fn require_env(&self, e: Option<&E>) -> Res<()> {
        if e.is_some_and(|e| self.is_env(e)) {
            Ok(())
        } else {
            Err("expected the contract's Env argument".into())
        }
    }

    fn constructor(&mut self, e: &E) -> Res<Option<Handle>> {
        if let E::MethodCall(m) = e {
            if m.turbofish.is_none()
                && matches!(self.handle(&m.receiver), Some(Handle::Service("deployer")))
            {
                return self.deployer(m);
            }
        }
        let E::Call(c) = e else { return Ok(None) };
        let Ok(path) = path(&c.func) else {
            return Ok(None);
        };
        let Some(ns) = path.strip_suffix("::new") else {
            return Ok(None);
        };
        let name = match ns {
            "token::Client" | "token::TokenClient" => "token::TokenClient",
            "token::StellarAssetClient" => "token",
            _ if self
                .defs
                .clients
                .keys()
                .any(|k| k.starts_with(&format!("{ns}::"))) =>
            {
                ns
            }
            "TokenClient" => "token::TokenClient",
            "StellarAssetClient" => "token",
            _ => return Ok(None),
        };
        count(&path, c.args.len(), 2)?;
        self.require_env(Some(&c.args[0]))?;
        let target = self.expr(&c.args[1], Some(&Ty::Address))?;
        Ok(Some(Handle::Client(name.to_owned(), target)))
    }

    pub(super) fn bind_handle(
        &mut self,
        pat: &syn::Pat,
        e: &E,
        annotation: Option<&Ty>,
        code: &mut Code,
    ) -> Res<bool> {
        // Evaluate every captured value exactly once at the let binding.
        let handle = match self.constructor(e)? {
            Some(Handle::Client(name, target)) => Handle::Client(name, self.save(target, code)),
            Some(Handle::Deploy(base, salt)) => {
                Handle::Deploy(self.save(base, code), salt.map(|v| self.save(v, code)))
            }
            _ => match self.handle(e) {
                Some(h) => h,
                None => return Ok(false),
            },
        };
        let syn::Pat::Ident(p) = pat else {
            return Err("bind an SDK handle to a name".into());
        };
        let key = p.ident.to_string();
        if annotation.is_some()
            || p.mutability.is_some()
            || p.by_ref.is_some()
            || p.subpat.is_some()
        {
            return Err("use an immutable, inferred binding for an SDK handle".into());
        }
        if key == "result"
            || self.defs.storage.contains_key(&key)
            || self.env == Some(&key)
            || self.handles.contains_key(&key)
        {
            return Err(format!("reserved handle name {key}"));
        }
        // The constructor above already captured the target. A client can
        // now shadow the address until block scope restores the outer names.
        self.names.remove(&key);
        self.handles.insert(key, handle);
        Ok(true)
    }

    fn publish(&mut self, s: &syn::ExprStruct) -> Res<Expr> {
        let name = s.path.to_token_stream().to_string();
        let event = self
            .defs
            .events
            .get(&name)
            .ok_or_else(|| format!("unknown event {name}"))?;
        if s.rest.is_some() || s.fields.len() != event.fields.len() {
            return Err(format!("provide every field of {name} exactly once"));
        }
        let mut args = BTreeMap::new();
        let mut code = vec![];
        let ordered = s
            .fields
            .iter()
            .zip(&event.fields)
            .all(|(f, (id, _))| f.member.to_token_stream().to_string() == *id);
        for f in &s.fields {
            let key = f.member.to_token_stream().to_string();
            let (_, ty) = event
                .fields
                .iter()
                .find(|(id, _)| *id == key)
                .ok_or_else(|| format!("unknown {name} field {key}"))?;
            let v = self.expr(&f.expr, Some(ty))?;
            // Evaluate in source order, then encode in declaration order.
            let v = if ordered { v } else { self.save(v, &mut code) };
            if args.insert(key.clone(), v).is_some() {
                return Err(format!("duplicate {name} field {key}"));
            }
        }
        let values = event
            .fields
            .iter()
            .map(|(id, _)| args.remove(id).unwrap())
            .collect();
        code.extend(Expr::call(Op::Event(name), values, Ty::Void).code);
        Ok(Expr { ty: Ty::Void, code })
    }

    pub(super) fn sdk_method(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        use Handle::*;
        let method = m.method.to_string();
        let id = method.as_str();
        let args = m.args.iter().collect::<Args>();
        // The SDK can convert tuple literals straight into Vec<Val>, as
        // used for custom auth and dynamic invocation arguments.
        if let ("into_val", E::Tuple(tuple), Some(Ty::Vec(element))) =
            (id, m.receiver.as_ref(), hint)
        {
            if **element == Ty::Val {
                count("into_val", args.len(), 1)?;
                self.require_env(args.first().copied())?;
                return self
                    .collection("vec", tuple.elems.iter().collect(), hint)
                    .map(Some);
            }
        }
        if matches!(id, "is_ok" | "is_err") && args.is_empty() && m.turbofish.is_none() {
            if let Some(&(i, _)) = path(&m.receiver).ok().and_then(|s| self.names.get(&s)) {
                if self.iterator_results.contains_key(&i) {
                    let flag = Expr::one(Ty::Bool, Step::Get(i));
                    return Ok(Some(if id == "is_ok" {
                        flag
                    } else {
                        self.arithmetic("==", flag, Expr::literal(Ty::Bool, 0))?
                    }));
                }
            }
        }
        if let (E::MethodCall(inner), "is_some" | "is_none", [], None) =
            (&*m.receiver, id, args.as_slice(), &m.turbofish)
        {
            if inner.method == "remove" {
                return self.mutate(inner, mutation::Use::Presence(id == "is_some"));
            }
        }
        if let Some(changed) = self.mutate(m, mutation::Use::Value)? {
            return Ok(Some(changed));
        }
        if id == "concat" && m.turbofish.is_none() {
            return self.concat(m).map(Some);
        }
        if id == "to_buffer" {
            return self.fixed_buffer(m).map(Some);
        }
        if id == "copy_into_slice" && m.turbofish.is_none() {
            return self.copy_into_slice(m).map(Some);
        }
        let receiver = self.handle(&m.receiver);
        if matches!(receiver, Some(Env))
            && matches!(id, "invoke_contract" | "try_invoke_contract")
            && m.turbofish.is_some()
        {
            return self.typed_invocation(m).map(Some);
        }
        if matches!(receiver, Some(Service("prng"))) && id != "seed" {
            return self.random(m, hint).map(Some);
        }
        if let Some(Domain(domain)) = receiver {
            return self.storage_op(domain, m, hint).map(Some);
        }
        if m.turbofish.is_some() {
            return Err(
                "type arguments are only supported on storage get, update and try_update".into(),
            );
        }
        if let (E::Struct(s), "publish") = (&*m.receiver, id) {
            count("publish", args.len(), 1)?;
            self.require_env(args.first().copied())?;
            return self.publish(s).map(Some);
        }
        if let (
            E::MethodCall(get),
            "unwrap" | "unwrap_optimized" | "unwrap_or" | "unwrap_or_default",
        ) = (&*m.receiver, id)
        {
            if get.method == "get" {
                if let Some(Domain(domain)) = self.handle(&get.receiver) {
                    return self.unwrap_storage(domain, get, id, args, hint).map(Some);
                }
            }
        }
        let receiver = match receiver {
            Some(h) => h,
            None => match self.constructor(&m.receiver)? {
                Some(h) => h,
                None => return Ok(None),
            },
        };
        let ns = match (receiver, id) {
            (Storage, "max_ttl") => {
                count(id, args.len(), 0)?;
                let seq = self.call("ledger::sequence", vec![], None)?;
                let max = self.call("ledger::max_live_until_ledger", vec![], None)?;
                let upper = self.arithmetic("max", max, seq.clone())?;
                return self.arithmetic("-", upper, seq).map(Some);
            }
            (Deploy(base, salt), _) => return self.deploy_method(base, salt, id, args).map(Some),
            (Client(name, target), _) => {
                return self.client_method(&name, id, args, Some(target)).map(Some)
            }
            (
                Env,
                "current_contract_address"
                | "invoke_contract"
                | "try_invoke_contract"
                | "authorize_as_current_contract"
                | "get_delegated_signers"
                | "delegate_auth",
            ) => "env",
            (
                Service("ledger"),
                "sequence"
                | "timestamp"
                | "protocol_version"
                | "network_id"
                | "max_live_until_ledger",
            ) => "ledger",
            (Service(service @ ("crypto" | "bn254" | "bls12_381")), _) => {
                return self.crypto(service, id, args).map(Some)
            }
            (Service("events"), "publish_event") => {
                count(id, args.len(), 1)?;
                let arg = match args[0] {
                    E::Reference(r) => &*r.expr,
                    a => a,
                };
                let E::Struct(s) = arg else {
                    return Err("publish_event needs a contract event struct literal".into());
                };
                return self.publish(s).map(Some);
            }
            (Service("logs"), "add") => {
                count(id, args.len(), 2)?;
                let (
                    E::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(_),
                        ..
                    }),
                    E::Reference(r),
                ) = (args[0], args[1])
                else {
                    return Err("use logs().add with a literal message and &[values]".into());
                };
                let E::Array(values) = &*r.expr else {
                    return Err("pass an array literal of log values".into());
                };
                // Logs::add evaluates the arguments in release mode, then
                // omits the debug-only host call. Retain argument effects.
                let mut code = vec![];
                for element in &values.elems {
                    code.extend(self.expr(element, Some(&Ty::Val))?.code);
                    code.push(Step::Drop);
                }
                code.extend(Expr::void().code);
                return Ok(Some(Expr { ty: Ty::Void, code }));
            }
            (Service("custom_account"), "get_delegated_signers" | "delegate_auth") => {
                "custom_account"
            }
            (Service("deployer"), method) if method.starts_with("extend_ttl") => {
                return self.extend_contract(method, args).map(Some)
            }
            (Service("deployer"), "update_current_contract_wasm") => "deployer",
            (Service("deployer"), "update_current_contract") => {
                return self.replace_executable(args).map(Some)
            }
            (Service("deployer"), "upload_contract_wasm") => {
                return self.call("host::upload_wasm", args, hint).map(Some)
            }
            (Service("prng"), "seed") => {
                return self.call("host::prng_reseed", args, hint).map(Some)
            }
            _ => return Err(format!("unsupported SDK method {id}")),
        };
        self.call(&format!("{ns}::{id}"), args, hint).map(Some)
    }
}
