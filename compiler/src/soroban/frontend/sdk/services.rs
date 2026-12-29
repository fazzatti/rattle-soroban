//! A service type is a lexical handle constraint. Keep these paths distinct
//! from identically named user data, and never pass a service over the ABI.
use super::*;
use syn::{ExprCall, ExprMethodCall, Type};

impl Handle {
    pub(super) fn service_name(&self) -> Option<&'static str> {
        use Handle::*;
        Some(match self {
            Env => "Env",
            Storage => "Storage",
            Domain(Store::Persistent) => "Persistent",
            Domain(Store::Temporary) => "Temporary",
            Domain(Store::Instance) => "Instance",
            Domain(Store::ExecutableRefs) => "ExecutableRefs",
            Service("prng") => "Prng",
            Service("ledger") => "Ledger",
            Service("logs") => "Logs",
            Service("events") => "Events",
            Service("crypto") => "Crypto",
            Service("crypto_hazmat") => "CryptoHazmat",
            Service("bn254") => "Bn254",
            Service("bls12_381") => "Bls12_381",
            Service("custom_account") => "CustomAccount",
            Service("deployer") => "Deployer",
            Deploy(_, Some(_)) => "DeployerWithAddress",
            Deploy(_, None) => "DeployerWithAsset",
            _ => return None,
        })
    }
}

// parse::modules canonicalizes imports and aliases without erasing their
// namespace. Only the final method may carry type arguments.
pub(super) fn owner<'a>(
    mut path: &'a syn::Path,
    mut tail: usize,
    types: &'a types::Names,
) -> Res<Option<String>> {
    // Follow only concrete aliases. Ordinary types, cyclic aliases and
    // parameterized aliases still go through the regular type checker.
    for _ in 0..48 {
        if path.segments.len() != tail + 1 || !path.segments[0].arguments.is_none() {
            break;
        }
        let Some(Type::Path(syn::TypePath {
            qself: None,
            path: alias,
        })) = types.aliases.get(&path.segments[0].ident.to_string())
        else {
            break;
        };
        path = alias;
        tail = 0;
    }
    if path
        .segments
        .first()
        .is_none_or(|s| s.ident != "soroban_sdk")
    {
        return Ok(None);
    }
    let n = path.segments.len() - tail;
    let mut parts = path.segments.iter().take(n);
    let mut names = parts
        .clone()
        .skip(1)
        .map(|p| p.ident.to_string())
        .collect::<Vec<_>>();
    if !parse::sdk_service(&names) {
        return Ok(None);
    }
    if parts.any(|p| !p.arguments.is_none()) {
        return Err("SDK service types take no parameters".into());
    }
    Ok(names.pop())
}

impl Helper {
    pub(in crate::soroban) fn service_alias(t: &Type, names: &types::Names) -> Res<bool> {
        Ok(matches!(t,Type::Path(t) if t.qself.is_none() && owner(&t.path, 0, names)?.is_some()))
    }
}

pub(super) fn invocation(
    c: &ExprCall,
    names: &types::Names,
) -> Res<Option<(String, ExprMethodCall)>> {
    let E::Path(f) = borrows::strip(&c.func) else {
        return Ok(None);
    };
    let method = f.path.segments.last().unwrap();
    let (path, tail) = match &f.qself {
        Some(q) => {
            let Type::Path(p) = q.ty.as_ref() else {
                return Ok(None);
            };
            if q.position != 0 || f.path.segments.len() != 1 || p.qself.is_some() {
                return Ok(None);
            }
            (&p.path, 0)
        }
        None => (&f.path, 1),
    };
    let env = path.segments.len() == tail + 1
        && path.segments[0].ident == "Env"
        && path.segments[0].arguments.is_none()
        && (Handle::Env.accessor(&method.ident.to_string()).is_some()
            || matches!(
                method.ident.to_string().as_str(),
                "current_contract_address"
                    | "invoke_contract"
                    | "try_invoke_contract"
                    | "authorize_as_current_contract"
                    | "panic_with_error"
            ));
    let name = if env {
        "Env".to_owned()
    } else if let Some(name) = owner(path, tail, names)? {
        name
    } else {
        return Ok(None);
    };
    let mut args = c.args.iter();
    let receiver = args
        .next()
        .ok_or_else(|| format!("{name}::{} needs a receiver", method.ident))?;
    let call = ExprMethodCall {
        attrs: c.attrs.clone(),
        receiver: Box::new(receiver.clone()),
        dot_token: Default::default(),
        method: method.ident.clone(),
        turbofish: match &method.arguments {
            syn::PathArguments::AngleBracketed(args) => Some(args.clone()),
            _ => None,
        },
        paren_token: c.paren_token,
        args: args.cloned().collect(),
    };
    Ok(Some((name, call)))
}

impl Scope<'_> {
    // Env never enters the guest ABI, but UFCS still needs to distinguish
    // an owned parameter from a reference, including inside a capture.
    pub(in crate::soroban::frontend) fn install_env(&mut self, function: &str) {
        let env = self.defs.environments.get(function);
        self.env = env.map(|(name, _)| name.as_str());
        if let Some((name, true)) = env {
            self.handles
                .insert(name.clone(), Handle::SharedService(Box::new(Handle::Env)));
        }
    }

    pub(in crate::soroban::frontend) fn shared_service(&self, expr: &E) -> bool {
        let (value, borrowed) = events::operand(expr);
        borrowed
            || matches!(value, E::MethodCall(m) if m.method == "env")
            || matches!(value, E::Call(c)
                if matches!(&*c.func, E::Path(p) if p.path.segments.last().unwrap().ident == "env")
                    && matches!(self.handle(value), Some(Handle::Env)))
            || matches!(
                path(value)
                    .ok()
                    .filter(|key| self.env != Some(key.as_str()) || !self.names.contains_key(key))
                    .and_then(|key| self.handles.get(&key)),
                Some(Handle::SharedService(_))
            )
    }

    pub(super) fn bind_typed_service(
        &mut self,
        p: &syn::PatType,
        init: &syn::LocalInit,
        code: &mut Code,
    ) -> Res<bool> {
        let (ty, shared) = match p.ty.as_ref() {
            Type::Reference(t) if t.mutability.is_none() => (&*t.elem, true),
            t => (t, false),
        };
        let Type::Path(t) = ty else { return Ok(false) };
        if t.qself.is_some() {
            return Ok(false);
        }
        let Some(name) = owner(&t.path, 0, &self.defs.names)? else {
            return Ok(false);
        };
        if let syn::Pat::Ident(binding) = &*p.pat {
            let id = &binding.ident;
            if init.diverge.is_none()
                && self.shared_service(&init.expr) == shared
                && self.bind_handle(&p.pat, &init.expr, None, code)?
                && self
                    .handle(&syn::parse_quote!(#id))
                    .and_then(|h| h.service_name())
                    == Some(name.as_str())
            {
                return Ok(true);
            }
        }
        Err(format!(
            "expected a matching {}{name} service binding",
            if shared { "&" } else { "" }
        ))
    }

    pub(in crate::soroban::frontend) fn service_receiver(
        &self,
        owner: &str,
        receiver: &E,
    ) -> Res<Handle> {
        if !self.shared_service(receiver) {
            return Err(format!("borrow the {owner} service receiver"));
        }
        if owner == "Env" && self.is_env(receiver) {
            return Ok(Handle::Env);
        }
        self.handle(receiver)
            .filter(|h| h.service_name() == Some(owner))
            .ok_or_else(|| format!("expected a {owner} service receiver"))
    }

    pub(in crate::soroban::frontend) fn associated_service_call(
        &mut self,
        c: &ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some((owner, mut method)) = invocation(c, &self.defs.names)? else {
            return Ok(None);
        };
        // A temporary deployer may evaluate an address or salt with side
        // effects. Use the captured operands directly instead of repeating
        // the constructor in sdk_method.
        if matches!(owner.as_str(), "DeployerWithAddress" | "DeployerWithAsset")
            && self.shared_service(&method.receiver)
        {
            if let Some(Handle::Deploy(base, salt)) = self.constructor(&method.receiver)? {
                if (owner == "DeployerWithAddress") != salt.is_some() {
                    return Err(format!("expected a {owner} service receiver"));
                }
                return self.deploy_method(base, salt, &method).map(Some);
            }
        }
        self.service_receiver(&owner, &method.receiver)?;
        if owner == "Env" && self.handle(&method.receiver).is_none() {
            // The qualified receiver fixes the target of &Default::default().
            *method.receiver = syn::parse_quote!(Env::default());
        }
        self.sdk_method(&method, hint)
    }
}
