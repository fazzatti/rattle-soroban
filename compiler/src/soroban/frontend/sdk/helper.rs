//! Owned and shared SDK parameters are lexical handles. Resolve the
//! declared owner once and capture each runtime operand in caller order.
use super::*;
use parse::SdkParameter;
use syn::{GenericArgument, PathArguments, Type};

impl Helper {
    pub(in crate::soroban) fn index_handles(
        body: &mut parse::Body,
        defs: &Defs,
        offset: usize,
    ) -> Res<()> {
        let range = Self::prng_bound_item(body, defs)?;
        let sig = &mut body.sig;
        for (pos, input) in sig.inputs.iter_mut().skip(offset).enumerate() {
            let syn::FnArg::Typed(arg) = input else {
                continue;
            };
            if let Some(item) = range.filter(|_| pos == 1) {
                let syn::Pat::Ident(pat) = arg.pat.as_ref() else {
                    return Err("give the GenRange argument a name".into());
                };
                if pat.by_ref.is_some() || pat.subpat.is_some() || pat.mutability.is_some() {
                    return Err("pass the named GenRange argument by value".into());
                }
                body.handles.insert(
                    pos,
                    (
                        pat.ident.to_string(),
                        SdkParameter::PrngRange(Box::new(item.clone())),
                    ),
                );
                *arg.ty = syn::parse_quote!(());
                continue;
            }
            let (ty, shared, exclusive) = match arg.ty.as_mut() {
                Type::Reference(r) => (r.elem.as_mut(), true, r.mutability.is_some()),
                owned => (owned, false, false),
            };
            let Type::Path(t) = ty else {
                continue;
            };
            if t.qself.is_some()
                || sig
                    .generics
                    .type_params()
                    .any(|p| t.path.is_ident(&p.ident))
            {
                continue;
            }
            let mutable =
                matches!(arg.pat.as_ref(), syn::Pat::Ident(pat) if pat.mutability.is_some());
            let kind = if t.path.segments.len() == 1
                && defs
                    .events
                    .contains_key(&t.path.segments[0].ident.to_string())
            {
                let (owner, permanent) =
                    events::event_type(defs, &t.path.segments[0], Some(&sig.generics))?;
                SdkParameter::Event {
                    owner,
                    shared,
                    permanent,
                }
            } else if let Some(owner) = services::owner(&t.path, 0, &defs.names)? {
                SdkParameter::Service { owner, shared }
            } else {
                // A client lifetime is phantom on the guest. Check the
                // declaration before erasing the outer reference lifetime.
                let lifetime = match &t.path.segments.last().unwrap().arguments {
                    PathArguments::AngleBracketed(g) => match g.args.first() {
                        Some(GenericArgument::Lifetime(l))
                            if sig
                                .generics
                                .lifetimes()
                                .any(|p| p.lifetime.ident == l.ident) =>
                        {
                            Some(l.ident.to_string())
                        }
                        _ => None,
                    },
                    _ => None,
                };
                let Some(owner) = defs.client_owner(&t.path, false, lifetime.as_deref())? else {
                    continue;
                };
                SdkParameter::Client {
                    owner,
                    shared,
                    mutable,
                }
            };
            let syn::Pat::Ident(pat) = arg.pat.as_ref() else {
                return Err(if shared {
                    "give a borrowed SDK handle a name"
                } else {
                    "give an owned SDK handle a name"
                }
                .into());
            };
            if exclusive
                || pat.by_ref.is_some()
                || (mutable && !matches!(kind, SdkParameter::Client { shared: false, .. }))
                || pat.subpat.is_some()
            {
                if matches!(kind, SdkParameter::Event { .. }) {
                    return Err(
                        "pass a named event by value or with an immutable & parameter".into(),
                    );
                }
                return Err("borrow a service or client with an immutable & parameter".into());
            }
            body.handles.insert(pos, (pat.ident.to_string(), kind));
            // Retain the source position and the outer lifetime for the
            // regular argument checks. As for callbacks, no unit is emitted.
            *ty = syn::parse_quote!(());
        }
        Ok(())
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn capture_handle(
        &mut self,
        parameter: &(String, SdkParameter),
        arg: &E,
        captures: &mut BTreeMap<String, Handle>,
    ) -> Res<Expr> {
        self.capture_typed_handle(parameter, arg, captures, None)
    }

    pub(in crate::soroban::frontend) fn capture_typed_handle(
        &mut self,
        parameter: &(String, SdkParameter),
        arg: &E,
        captures: &mut BTreeMap<String, Handle>,
        parameters: Option<&generic::Parameters>,
    ) -> Res<Expr> {
        let (name, expected) = parameter;
        let mut code = vec![];
        let borrowed = self.shared_service(arg);
        // An accessor on a temporary client's Env still evaluates the
        // constructor's address, even if the helper never uses the service.
        let replacement;
        let arg = if let Some((value, address)) = self.inline_client_env(arg) {
            code.extend(self.evaluate_target(address)?);
            replacement = value;
            &replacement
        } else {
            arg
        };
        let handle = if matches!(
            expected,
            SdkParameter::Event { .. } | SdkParameter::PrngRange(_)
        ) {
            None
        } else {
            match self.constructor(arg)? {
                Some(h) => Some(h),
                None => self.handle(arg),
            }
        };
        let (handle, shared) = match expected {
            // The range binding itself enforces consumption for both
            // saved spans and delegated RangeBounds values.
            SdkParameter::PrngRange(item) => {
                let item = Helper::prng_item_type(item, self.defs, parameters)?;
                (self.prng_bounds(arg, &item, &mut code)?, true)
            }
            SdkParameter::Event {
                owner,
                shared,
                permanent,
            } => {
                // A literal must run every initializer in the caller,
                // including fields the helper never observes. A bound
                // event already points at its immutable capture slots.
                let mut event = self.capture_event(arg, false, false, &mut code)?;
                if &event.owner != owner || event.shared != *shared {
                    let mode = if *shared { "a borrowed" } else { "an owned" };
                    return Err(format!("expected {mode} {owner} event for {name}"));
                }
                event.require(permanent)?;
                // A generic helper may only assume the lifetime
                // guarantees in its own signature.
                event.permanent.clone_from(permanent);
                if let Some([Step::Get(slot)]) = event.fields.first().map(|v| v.code.as_slice()) {
                    if *shared {
                        self.loaned.insert(*slot);
                    } else if self.loaned.contains(slot) {
                        return Err("cannot move a borrowed event".into());
                    }
                }
                (Handle::Event(event), *shared)
            }
            SdkParameter::Service { owner, shared } => {
                let Some(mut service) = handle
                    .filter(|h| h.service_name() == Some(owner.as_str()) && borrowed == *shared)
                else {
                    let mode = if *shared { "a borrowed" } else { "an owned" };
                    return Err(format!("expected {mode} {owner} service for {name}"));
                };
                if let Handle::Deploy(base, salt) = service {
                    service = Handle::Deploy(
                        self.save(base, &mut code),
                        salt.map(|v| self.save(v, &mut code)),
                    );
                }
                if *shared {
                    service = Handle::SharedService(Box::new(service));
                }
                (service, *shared)
            }
            SdkParameter::Client {
                owner,
                shared,
                mutable,
            } => {
                let Some(Handle::Client(mut client)) = handle.filter(|h| {
                    matches!(h, Handle::Client(c) if &c.owner == owner && (c.shared || events::operand(arg).1) == *shared)
                }) else {
                    let mode = if *shared { "a borrowed" } else { "an owned" };
                    return Err(format!("expected {mode} {owner} client for {name}"));
                };
                // Only a named client owns its saved target slot. A
                // constructor can read a caller's Address without
                // borrowing the address variable for the entire call.
                if let (E::Path(_), [Step::Get(slot)]) =
                    (events::operand(arg).0, client.target.code.as_slice())
                {
                    if !*shared && self.loaned.contains(slot) {
                        return Err("cannot move a borrowed SDK client".into());
                    }
                    self.loaned.insert(*slot);
                }
                client.shared = *shared;
                // An owned mutable client can retarget only its own copy
                // of the captured address. The caller's slot is never reused.
                client.target = self.save(client.target, &mut code);
                client.writable = match client.target.code.as_slice() {
                    [Step::Get(slot)] if *mutable => Some(*slot),
                    _ => None,
                };
                (Handle::Client(client), *shared)
            }
        };
        if !shared {
            // A move of a named handle consumes that binding. Passing an
            // accessor or an explicit clone leaves its source available.
            if let Ok(id) = path(borrows::strip(arg)) {
                self.handles.remove(&id);
            }
        }
        captures.insert(name.clone(), handle);
        Ok(Expr { ty: Ty::Void, code })
    }
}
