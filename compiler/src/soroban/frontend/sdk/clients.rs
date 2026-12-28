//! Generated clients implement ordinary methods on a guest-only handle.
//! The address is the only part of the client sent to the host.
use super::*;
use syn::Type;

impl Scope<'_> {
    pub(super) fn client_function(&self, expr: &E) -> Res<Option<(String, String)>> {
        let E::Path(f) = borrows::strip(expr) else {
            return Ok(None);
        };
        let parts = &f.path.segments;
        let owner = if let Some(q) = &f.qself {
            let Type::Path(p) = &*q.ty else {
                return Ok(None);
            };
            if q.position != 0 || parts.len() != 1 || p.qself.is_some() {
                return Ok(None);
            }
            self.defs.client_owner(&p.path, false, None)?
        } else {
            self.defs.client_owner(&f.path, true, None)?
        };
        let Some(owner) = owner else { return Ok(None) };
        let method = parts.last().unwrap();
        if !method.arguments.is_none() {
            return Err("generated client methods have no type parameters".into());
        }
        Ok(Some((owner, method.ident.to_string())))
    }

    pub(super) fn client_constructor(&mut self, e: &E) -> Res<Option<Client>> {
        let (value, shared) = events::operand(e);
        let E::Call(c) = value else { return Ok(None) };
        let Some((owner, method)) = self.client_function(&c.func)? else {
            return Ok(None);
        };
        if method != "new" {
            return Ok(None);
        }
        count(&format!("{owner}::new"), c.args.len(), 2)?;
        self.require_env(Some(&c.args[0]))?;
        let target = self.expr(&c.args[1], Some(&Ty::Address))?;
        Ok(Some(Client {
            owner,
            target,
            writable: None,
            shared,
        }))
    }

    // A client annotation constrains the owner and the borrow, never a
    // Soroban value type. Bind once so a computed address runs only once.
    pub(in crate::soroban::frontend) fn bind_typed_client(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let (syn::Pat::Type(p), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        let (ty, borrowed) = match &*p.ty {
            Type::Reference(r) if r.mutability.is_none() => (&*r.elem, true),
            t => (t, false),
        };
        let Type::Path(path) = ty else {
            return Ok(false);
        };
        if path.qself.is_some() {
            return Ok(false);
        }
        let Some(owner) = self.defs.client_owner(&path.path, false, None)? else {
            return Ok(false);
        };
        if let syn::Pat::Ident(name) = &*p.pat {
            if init.diverge.is_none() && self.bind_handle(&p.pat, &init.expr, None, code)? {
                if let Some(Handle::Client(actual)) = self.handles.get(&name.ident.to_string()) {
                    if actual.owner == owner && actual.shared == borrowed {
                        return Ok(true);
                    }
                }
            }
        }
        Err(format!(
            "expected a matching {}{owner} client binding",
            if borrowed { "&" } else { "" }
        ))
    }

    pub(in crate::soroban::frontend) fn associated_client_call(
        &mut self,
        call: &syn::ExprCall,
    ) -> Res<Option<Expr>> {
        let Some((owner, method)) = self.client_function(&call.func)? else {
            return Ok(None);
        };
        if method == "new" {
            return Err(format!(
                "bind {owner}::new to a local or use it as a client receiver"
            ));
        }
        let mut args = call.args.iter().collect::<Args>();
        let mut target = None;
        if let Some(first) = args.first() {
            let client = match self.handle(first) {
                Some(Handle::Client(c)) => Some(c),
                _ => self.client_constructor(first)?,
            };
            if let Some(client) = client {
                if client.owner != owner {
                    return Err(format!(
                        "{owner}::{method} expects a {owner} receiver, got {}",
                        client.owner
                    ));
                }
                if !client.shared && !events::operand(first).1 {
                    return Err(format!("borrow the {owner} receiver of {owner}::{method}"));
                }
                // Keep the receiver ahead of the remaining arguments.
                // client_method emits its code first, just like a dot call.
                target = Some(client.target);
                args.remove(0);
            }
        }
        // Address-first calls are the legacy shorthand and keep their
        // wire-level result. A borrowed client gets the SDK's nested result.
        self.client_method(&owner, &method, args, target).map(Some)
    }
}
