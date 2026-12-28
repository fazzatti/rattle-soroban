//! Recognize SDK handles at compile time. Capture only runtime operands
//! such as client targets and event fields. Env never crosses the ABI.
use super::*;
use storage::Store;
pub(super) mod arguments;
mod clients;
mod helper;
mod services;
mod values;

#[derive(Clone)]
pub(super) struct Client {
    owner: String,
    target: Expr,
    pub(super) writable: Option<u32>,
    shared: bool,
}

#[derive(Clone)]
pub(super) enum Handle {
    Scratch(scratch::Scratch),
    Spare(heap::spare::Spare),
    Pointer(std::rc::Rc<position::Pointer>),
    Callback(std::rc::Rc<closures::Bound>),
    Cursor(std::rc::Rc<iterators::Cursor>),
    RangeState(std::rc::Rc<iterators::Span>),
    PrngRange(std::rc::Rc<prng::Bounds>),
    PrngBound(prng::Endpoint),
    SliceBounds(std::rc::Rc<collections::SliceBounds>),
    Env,
    SharedService(Box<Handle>),
    Storage,
    Domain(Store),
    Service(&'static str),
    // A bound client reads its address from a guest local. Only an
    // explicitly mutable binding may retarget subsequent calls.
    Client(Client),
    // A bound shared reference can be passed directly to Event::publish.
    Event(events::Capture),
    Deploy(Expr, Option<Expr>),
}

impl Handle {
    fn accessor(self, method: &str) -> Option<Self> {
        use Handle::*;
        match (self, method) {
            (Cursor(_) | RangeState(_) | PrngRange(_) | Scratch(_) | Spare(_), "clone") => None,
            (h, "clone") => Some(h),
            (
                Service("crypto" | "crypto_hazmat" | "bls12_381" | "bn254" | "deployer" | "prng")
                | Domain(Store::ExecutableRefs),
                "env",
            ) => Some(Env),
            (Service("token_utils"), "metadata") => Some(Service("token_metadata")),
            (Env, "storage") => Some(Storage),
            (Env, "executable_refs") => Some(Domain(Store::ExecutableRefs)),
            (Env, "events") => Some(Service("events")),
            (Env, "logs" | "logger") => Some(Service("logs")),
            (Env, "custom_account") => Some(Service("custom_account")),
            (Env, "ledger") => Some(Service("ledger")),
            (Env, "crypto") => Some(Service("crypto")),
            (Env, "crypto_hazmat") => Some(Service("crypto_hazmat")),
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
}

impl Scope<'_> {
    // On wasm the SDK's EnvImpl is the zero-sized Guest. Its Default
    // implementation forwards to the same imports as an injected Env.
    // Native testutils creates a host and is deliberately outside this path.
    // Module resolution canonicalizes renamed imports, and declarations
    // reserve the name Env. Only match the resulting SDK spelling.
    fn default_env(&self, call: &syn::ExprCall, expected: bool) -> bool {
        let E::Path(f) = borrows::strip(&call.func) else {
            return false;
        };
        let parts = &f.path.segments;
        if !call.args.is_empty()
            || parts.last().is_none_or(|s| s.ident != "default")
            || parts.iter().any(|s| !s.arguments.is_none())
            || self.defs.contracts.is_empty()
        {
            return false;
        }
        let default_trait = (parts.len() == 2
            && parts[0].ident == "Default"
            && !self.defs.names.local_traits.contains_key("Default")
            && !self.defs.names.aliases.contains_key("Default")
            && !self.defs.types.contains_key("Default"))
            || (parts.len() == 4
                && parts[0].ident == "core"
                && parts[1].ident == "default"
                && parts[2].ident == "Default");
        match &f.qself {
            None => (parts.len() == 2 && parts[0].ident == "Env") || (expected && default_trait),
            Some(q) => {
                matches!(&*q.ty, syn::Type::Path(p) if p.qself.is_none() && p.path.is_ident("Env"))
                    && q.position + 1 == parts.len()
                    && (q.position == 0 || default_trait)
            }
        }
    }

    pub(super) fn handle(&self, e: &E) -> Option<Handle> {
        use Handle::*;
        match e {
            E::Reference(r) if r.mutability.is_none() => self.handle(&r.expr),
            E::Paren(p) => self.handle(&p.expr),
            E::Field(f)
                if matches!(&f.member, syn::Member::Named(name) if name=="env")
                    && matches!(self.handle(&f.base), Some(Client(..))) =>
            {
                Some(Env)
            }
            E::Call(c) if c.args.is_empty() && self.default_env(c, false) => Some(Env),
            E::Call(c) if c.args.len() == 1 => {
                if let Some((owner, m)) = services::invocation(c, &self.defs.names).ok()? {
                    if m.turbofish.is_none() {
                        return self
                            .service_receiver(&owner, &m.receiver)
                            .ok()?
                            .accessor(&m.method.to_string());
                    }
                    return None;
                }
                if self.qualified_env(c) {
                    return Some(Env);
                }
                match path(&c.func).ok()?.as_str() {
                    "__token_TokenUtils::new" if self.is_env(&c.args[0]) => {
                        Some(Service("token_utils"))
                    }
                    "__token_Metadata::new" if self.is_env(&c.args[0]) => {
                        Some(Service("token_metadata"))
                    }
                    _ => None,
                }
            }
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
                self.handle(&m.receiver)?.accessor(&m.method.to_string())
            }
            _ => {
                let id = path(e).ok()?;
                if Some(id.as_str()) == self.env {
                    // An arm may hide either Env or &Env. Do not fall
                    // through to the saved shared-service handle.
                    (!self.names.contains_key(&id)).then_some(Env)
                } else if !self.names.contains_key(&id)
                    && self.defs.events.get(&id).is_some_and(|event| event.unit)
                {
                    Some(Event(events::Capture::unit(id)))
                } else {
                    match self.handles.get(&id)? {
                        SharedService(handle) => Some(*handle.clone()),
                        h => Some(h.clone()),
                    }
                }
            }
        }
    }

    pub(super) fn is_env(&self, e: &E) -> bool {
        // Only infer Default's target in a position that expects an Env.
        // In particular, never consume an ordinary Default::default()
        // initializer in an untyped let as an SDK handle.
        let value = match borrows::strip(e) {
            E::Reference(r) if r.mutability.is_none() => borrows::strip(&r.expr),
            other => other,
        };
        matches!(value, E::Call(c) if self.default_env(c, true))
            || matches!(self.handle(e), Some(Handle::Env))
    }

    pub(super) fn require_env(&self, e: Option<&E>) -> Res<()> {
        if e.is_some_and(|e| self.is_env(e)) {
            Ok(())
        } else {
            Err("expected the contract's Env argument".into())
        }
    }

    fn constructor(&mut self, e: &E) -> Res<Option<Handle>> {
        let value = events::operand(e).0;
        if let E::Call(c) = value {
            if let Some((owner, m)) = services::invocation(c, &self.defs.names)? {
                if owner == "Deployer"
                    && m.turbofish.is_none()
                    && m.method.to_string().starts_with("with_")
                {
                    self.service_receiver(&owner, &m.receiver)?;
                    return self.deployer(&m);
                }
            }
        }
        if let E::MethodCall(m) = value {
            if m.turbofish.is_none()
                && matches!(self.handle(&m.receiver), Some(Handle::Service("deployer")))
            {
                return self.deployer(m);
            }
        }
        Ok(self.client_constructor(e)?.map(Handle::Client))
    }

    pub(super) fn client_address(&mut self, f: &syn::ExprField) -> Res<Option<Expr>> {
        if !matches!(&f.member, syn::Member::Named(name) if name=="address") {
            return Ok(None);
        }
        let base = borrows::strip(&f.base);
        let handle = if matches!(base, E::Call(_)) {
            self.constructor(base)?
        } else {
            self.handle(base)
        };
        Ok(match handle {
            Some(Handle::Client(client)) => Some(client.target),
            _ => None,
        })
    }

    // A temporary client owns an Env and an Address. Even if only the
    // environment is read, evaluating the address argument can have
    // effects. Replace just the receiver spine and keep that evaluation
    // before all method arguments. Named clients already captured it.
    fn inline_client_env<'b>(&self, expr: &'b E) -> Option<(E, &'b E)> {
        match expr {
            E::Field(f) if matches!(&f.member,syn::Member::Named(id) if id=="env") => {
                let E::Call(c) = borrows::strip(&f.base) else {
                    return None;
                };
                let (_, method) = self.client_function(&c.func).ok()??;
                if method != "new" {
                    return None;
                }
                (c.args.len() == 2 && self.is_env(&c.args[0])).then(|| {
                    // A Default inferred from the constructor no longer
                    // has that type context after replacing the client.
                    let env = if self.handle(&c.args[0]).is_some() {
                        c.args[0].clone()
                    } else {
                        syn::parse_quote!(Env::default())
                    };
                    (env, &c.args[1])
                })
            }
            E::MethodCall(m) => {
                let (env, address) = self.inline_client_env(&m.receiver)?;
                let mut call = m.clone();
                *call.receiver = env;
                Some((E::MethodCall(call), address))
            }
            E::Paren(p) => self.inline_client_env(&p.expr),
            E::Reference(r) if r.mutability.is_none() => self.inline_client_env(&r.expr),
            _ => None,
        }
    }

    fn evaluate_target(&mut self, arg: &E) -> Res<Code> {
        let mut code = self.expr(arg, Some(&Ty::Address))?.code;
        code.push(Step::Drop);
        Ok(code)
    }

    // A local Env annotation is a handle constraint, never a wire type.
    // Keep the original expression for temporary client.env projections:
    // bind_handle evaluates their address argument exactly once.
    pub(super) fn bind_typed_env(&mut self, local: &syn::Local, code: &mut Code) -> Res<bool> {
        let (syn::Pat::Type(p), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        if self.bind_typed_service(p, init, code)? || self.bind_typed_event(p, init, code)? {
            return Ok(true);
        }
        let (ty, value) = match (&*p.ty, borrows::strip(&init.expr)) {
            (syn::Type::Reference(t), E::Reference(r))
                if t.mutability.is_none() && r.mutability.is_none() =>
            {
                (&*t.elem, borrows::strip(&r.expr))
            }
            pair => pair,
        };
        if !matches!(ty,syn::Type::Path(t) if t.qself.is_none() && t.path.is_ident("Env"))
            || self.defs.contracts.is_empty()
        {
            return Ok(false);
        }
        if init.diverge.is_some() || matches!(value, E::Reference(_)) {
            return Err("use a matching immutable Env binding".into());
        }
        if matches!(value,E::Call(c) if self.default_env(c, true)) {
            let default = if matches!(&*p.ty, syn::Type::Reference(_)) {
                syn::parse_quote!(&Env::default())
            } else {
                syn::parse_quote!(Env::default())
            };
            return self.bind_handle(&p.pat, &default, None, code);
        }
        if self.is_env(value)
            || self
                .inline_client_env(value)
                .is_some_and(|(v, _)| self.is_env(&v))
        {
            return self.bind_handle(&p.pat, &init.expr, None, code);
        }
        Err("expected the guest Env in this binding".into())
    }

    pub(super) fn bind_handle(
        &mut self,
        pat: &syn::Pat,
        e: &E,
        annotation: Option<&Ty>,
        code: &mut Code,
    ) -> Res<bool> {
        // Evaluate every captured value exactly once at the let binding.
        if let Some((replacement, target)) = self.inline_client_env(e) {
            if self.handle(&replacement).is_some() {
                code.extend(self.evaluate_target(target)?);
                return self.bind_handle(pat, &replacement, annotation, code);
            }
        }
        let borrowed = events::operand(e).1;
        let mut handle = if self.inline_event(e) {
            Handle::Event(self.capture_event(e, false, false, code)?)
        } else if let Some(endpoint) = self.prng_endpoint(e)? {
            Handle::PrngBound(endpoint)
        } else {
            match self.constructor(e)? {
                Some(h @ Handle::Client(..)) => h,
                Some(Handle::Deploy(base, salt)) => {
                    Handle::Deploy(self.save(base, code), salt.map(|v| self.save(v, code)))
                }
                _ => match self.handle(e) {
                    Some(Handle::PrngRange(bounds)) => {
                        if borrowed {
                            return Err("pass the GenRange argument by value".into());
                        }
                        Handle::PrngRange(std::rc::Rc::new(bounds.take()?))
                    }
                    Some(Handle::SliceBounds(_)) if borrowed => {
                        return Err("pass a pair of slice bounds by value".into())
                    }
                    Some(Handle::Spare(_)) => {
                        return Err("an exclusive spare slice cannot be copied".into())
                    }
                    Some(Handle::Scratch(_)) => {
                        return Err(
                            "initialize a fresh MaybeUninit instead of copying scratch state"
                                .into(),
                        )
                    }
                    Some(Handle::Event(mut event)) => {
                        event.shared |= borrowed;
                        Handle::Event(event)
                    }
                    Some(h) => h,
                    None => return Ok(false),
                },
            }
        };
        let syn::Pat::Ident(p) = pat else {
            return Err("bind an SDK handle to a name".into());
        };
        let key = p.ident.to_string();
        if let Handle::Client(mut client) = handle {
            // Rebinding creates a separate address slot. Do not promote
            // borrowed clients to writable references.
            client.shared |= borrowed;
            client.target = self.save(client.target, code);
            client.writable = match client.target.code.as_slice() {
                [Step::Get(slot)]
                    if !client.shared
                        && p.mutability.is_some()
                        && matches!(borrows::strip(e), E::Call(_)) =>
                {
                    Some(*slot)
                }
                _ => None,
            };
            handle = Handle::Client(client);
        }
        if annotation.is_some()
            || (p.mutability.is_some()
                && !matches!(&handle, Handle::Client(c) if c.writable.is_some()))
            || p.by_ref.is_some()
            || p.subpat.is_some()
        {
            return Err("use an immutable, inferred binding for an SDK handle".into());
        }
        if handle.service_name().is_some() && self.shared_service(e) {
            handle = Handle::SharedService(Box::new(handle));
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

    pub(super) fn sdk_method(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        use Handle::*;
        if let Some((env, target)) = self.inline_client_env(&m.receiver) {
            let code = self.evaluate_target(target)?;
            let mut call = m.clone();
            *call.receiver = env;
            return self
                .expr(&E::MethodCall(call), hint)
                .map(|v| Some(pattern::append(code, v)));
        }
        let method = m.method.to_string();
        let id = method.as_str();
        let args = m.args.iter().collect::<Args>();
        // The SDK can convert tuple literals straight into Vec<Val>, as
        // used for custom auth and dynamic invocation arguments.
        if let ("into_val", E::Tuple(tuple), Some(Ty::Vec(element))) =
            (id, m.receiver.as_ref(), hint)
        {
            if **element == Ty::Val {
                if m.turbofish.is_some() {
                    return Err("into_val takes no method type arguments".into());
                }
                count("into_val", args.len(), 1)?;
                self.require_env(args.first().copied())?;
                if tuple.elems.len() > 13 {
                    return Err("SDK argument tuples accept at most 13 fields".into());
                }
                // Each field has its own Rust type. Capture the whole tuple
                // before an IntoVal conversion can call the host. Fields
                // already in SDK form can stay on the Wasm stack.
                let fields = self.service_fields(tuple, None)?;
                let capture = fields.iter().any(|f| f.ty.wire_safe().is_err());
                let mut code = vec![];
                let mut words = Vec::with_capacity(fields.len());
                for field in fields {
                    let value = if capture {
                        self.save(field, &mut code)
                    } else {
                        field
                    };
                    words.push(self.convert_sdk(value, Ty::Val, false)?);
                }
                let list = Expr::call(Op::Pack(vec![]), words, Ty::Vec(element.clone()));
                return Ok(Some(pattern::append(code, list)));
            }
        }
        if let Some(v) = self.conversion_method(m, hint)? {
            return Ok(Some(v));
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
        if let Some(v) = self.random_extension(m)? {
            return Ok(Some(v));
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
        if matches!(receiver, Some(Env)) && matches!(id, "invoke_contract" | "try_invoke_contract")
        {
            if let Some(call) = self.typed_invocation(m, hint)? {
                return Ok(Some(call));
            }
        }
        if matches!(receiver, Some(Service("prng"))) && id != "seed" {
            return self.random(m, hint).map(Some);
        }
        if let Some(Domain(domain)) = receiver {
            return self.storage_op(domain, m, hint).map(Some);
        }
        if m.turbofish.is_some()
            && !matches!(
                (&receiver, id),
                (Some(Env), "panic_with_error")
                    | (Some(Service("events")), "publish" | "publish_event")
                    | (
                        Some(Deploy(_, Some(_))) | None,
                        "deploy_v2" | "deploy_contract"
                    )
            )
        {
            return Err(format!("{id} takes no SDK type arguments"));
        }
        if matches!(receiver, Some(Service("token_metadata"))) {
            // Token metadata has a fixed instance Symbol key. Reuse the
            // ordinary storage path, including effects in specifications.
            // The service already validated its Env. It may have been a
            // temporary or captured handle with no injected parameter.
            return match (id, args.as_slice()) {
                ("set_metadata", [value]) => {
                    let set = syn::parse_quote!(instance.set::<_,TokenMetadata>(&symbol_short!("METADATA"),#value));
                    self.storage_op(Store::Instance, &set, hint)
                }
                ("get_metadata", []) => {
                    let get = syn::parse_quote!(instance.get::<_,TokenMetadata>(&symbol_short!("METADATA")));
                    self.unwrap_storage(Store::Instance, &get, "unwrap_optimized", vec![], hint)
                }
                _ => Err(format!("unsupported token metadata method or arity {id}")),
            }.map(Some);
        }
        if matches!(id, "publish" | "topics" | "data")
            && (matches!(&*m.receiver, E::Struct(_))
                || self.inline_event(&m.receiver)
                || matches!(receiver, Some(Event(..))))
        {
            count(id, args.len(), 1)?;
            self.require_env(args.first().copied())?;
            return self.event_method(&m.receiver, id).map(Some);
        }
        // Feed the expected type into this particular get. The storage
        // lowering also handles result inference from a fallback closure.
        if let (
            E::MethodCall(get),
            "unwrap" | "unwrap_optimized" | "expect" | "unwrap_or" | "unwrap_or_else"
            | "unwrap_or_default",
        ) = (borrows::strip(&m.receiver), id)
        {
            if get.method == "get" {
                if let Some(Domain(domain)) = self.handle(&get.receiver) {
                    if id == "expect" {
                        count(id, args.len(), 1)?;
                        combinators::explicit_message(args[0])?;
                        return self
                            .unwrap_storage(domain, get, "unwrap", vec![], hint)
                            .map(Some);
                    }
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
            (Env, "panic_with_error") => {
                count(id, args.len(), 1)?;
                let [ty] = arguments::types(m)?;
                return self.fail_as(args[0], hint, ty).map(Some);
            }
            (Storage, "max_ttl") => {
                count(id, args.len(), 0)?;
                let seq = self.call("ledger::sequence", vec![], None)?;
                let max = self.call("ledger::max_live_until_ledger", vec![], None)?;
                let upper = self.arithmetic("max", max, seq.clone())?;
                return self.arithmetic("-", upper, seq).map(Some);
            }
            (Deploy(base, salt), _) => return self.deploy_method(base, salt, m).map(Some),
            (Client(client), _) => {
                return self
                    .client_method(&client.owner, id, args, Some(client.target))
                    .map(Some)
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
            (Service(service @ ("crypto" | "crypto_hazmat" | "bn254" | "bls12_381")), _) => {
                return self.crypto(service, id, args).map(Some)
            }
            (Service("events"), "publish") => return self.publish_topics(m).map(Some),
            (Service("events"), "publish_event") => {
                count(id, args.len(), 1)?;
                return self.publish_event(m).map(Some);
            }
            (Service("logs"), "log" | "add") => {
                count(id, args.len(), 2)?;
                return self.log_arguments(args[0], args[1]).map(Some);
            }
            (Service("custom_account"), "get_delegated_signers" | "delegate_auth") => {
                "custom_account"
            }
            (Service("deployer"), method) if method.starts_with("extend_ttl") => {
                return self.extend_contract(method, args).map(Some)
            }
            (Service("deployer"), "upload_contract_wasm" | "update_current_contract_wasm") => {
                return self.deployment_wasm(id, args).map(Some)
            }
            (Service("deployer"), "update_current_contract") => {
                return self.replace_executable(args).map(Some)
            }
            (Service("prng"), "seed") => {
                return self.call("host::prng_reseed", args, hint).map(Some)
            }
            _ => return Err(format!("unsupported SDK method {id}")),
        };
        self.call(&format!("{ns}::{id}"), args, hint).map(Some)
    }
}
