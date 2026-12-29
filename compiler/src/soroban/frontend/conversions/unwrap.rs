//! SDK unwrap traits are implemented on the outcome, not its payload.
//! Keep the actual error of a conversion even if its success type is
//! inferred from the expression containing the unwrap.
use super::*;

impl Scope<'_> {
    pub(super) fn qualified_unwrap(
        &mut self,
        c: &syn::ExprCall,
        path: &syn::ExprPath,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let parts = &path.path.segments;
        if parts.len() != 2 {
            return Ok(None);
        }
        let owner = parts[0].ident.to_string();
        let id = parts[1].ident.to_string();
        if !matches!(
            (owner.as_str(), id.as_str()),
            ("UnwrapInfallible", "unwrap_infallible")
                | ("UnwrapOptimized", "unwrap_optimized" | "expect_optimized")
        ) || self.defs.types.contains_key(&owner)
        {
            return Ok(None);
        }
        if parts.iter().any(|p| !p.arguments.is_none()) {
            return Err(format!("{owner}::{id} takes no type arguments"));
        }
        count(&id, c.args.len(), 1 + usize::from(id == "expect_optimized"))?;
        if self.reference_depth(&c.args[0]) != 0 {
            return Err(format!("{owner}::{id} takes an owned value"));
        }
        let declared = path
            .qself
            .as_ref()
            .filter(|q| !matches!(*q.ty, syn::Type::Infer(_)))
            .map(|q| q.ty.as_ref());
        self.sdk_unwrap(&id, &c.args[0], c.args.get(1), declared, hint)
            .map(Some)
    }

    pub(super) fn sdk_unwrap(
        &mut self,
        id: &str,
        arg: &E,
        message: Option<&E>,
        declared: Option<&syn::Type>,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let input = borrows::strip(arg);
        let infallible = Ty::ConversionError(types::ConversionKind::Infallible);
        let mut receiver = if let Some(ty) = declared {
            self.initializer(arg, Some(&self.local_type(ty)?), false, inferred_error(ty))?
        } else if matches!(input, E::MethodCall(m) if m.method == "try_into_val" || m.method == "try_into")
            || matches!(input, E::Call(c) if matches!(&*c.func, E::Path(p)
                if p.path.segments.last().unwrap().ident == "try_from_val"))
        {
            // The element type can flow inward. An underscore on the
            // error asks the initializer for its actual associated Error.
            let result =
                hint.map(|t| Ty::LocalResult(Box::new(t.clone()), Box::new(Ty::OpaqueError)));
            self.initializer(input, result.as_ref(), false, true)?
        } else if matches!(input, E::MethodCall(get) if get.method == "get"
            && matches!(self.handle(&get.receiver), Some(sdk::Handle::Domain(_))))
        {
            let ty = hint.cloned().map(Ty::optional);
            self.expr(input, ty.as_ref())?
        } else {
            self.expr(input, None)?
        };
        let Some((_, err)) = outcomes::parts(&receiver.ty) else {
            return Err(format!("{id} requires an Option or Result"));
        };
        if id == "unwrap_infallible" && err != Some(&infallible) {
            return Err("unwrap_infallible requires Result<T, core::convert::Infallible>".into());
        }
        let mut code = vec![];
        if let Some(msg) = message {
            if !self.static_message(msg) {
                return Err("expect_optimized requires a static &str".into());
            }
            // A release guest discards the message, but Rust still
            // evaluates its expression after the receiver and before
            // testing the outcome, on both the success and trap paths.
            if !matches!(borrows::strip(msg), E::Lit(_) | E::Path(_)) {
                receiver = self.save(receiver, &mut code);
                code.extend(self.expr(msg, None)?.code);
                code.push(Step::Drop);
            }
        }
        let value = self.method(receiver, "unwrap", vec![], hint)?;
        Ok(pattern::append(code, value))
    }
}
