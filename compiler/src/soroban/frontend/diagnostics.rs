//! The compiler targets Soroban's release profile. Debug macros type-check
//! their inputs but must never evaluate them or contribute proof assumptions.
use super::*;

fn literal(e: &E) -> bool {
    matches!(
        e,
        E::Lit(syn::ExprLit {
            lit: syn::Lit::Str(_),
            ..
        })
    )
}

impl Scope<'_> {
    pub(super) fn compare_assertion(&mut self, name: &str, args: &[&E]) -> Res<Expr> {
        if !(args.len() == 2 || args.len() == 3 && literal(args[2])) {
            return Err(format!(
                "use {name}!(left, right) with an optional literal message"
            ));
        }
        let (left, right) = (args[0], args[1]);
        let test = if name.ends_with("_eq") {
            syn::parse_quote!((#left) == (#right))
        } else {
            syn::parse_quote!((#left) != (#right))
        };
        let test = self.expr(&test, Some(&Ty::Bool))?;
        Ok(Expr::call(Op::Assert, vec![test], Ty::Void))
    }

    pub(super) fn debug_only(&self, name: &str, args: &[&E]) -> Res<Expr> {
        // Keep storage inference, temporary locals and method effects out of
        // the emitted program, including when an argument mutates state.
        let mut schema = self.schema.clone();
        let mut scope = Scope {
            defs: self.defs,
            schema: &mut schema,
            env: self.env,
            associated: self.associated,
            handles: self.handles.clone(),
            local_keys: self.local_keys.clone(),
            digests: self.digests.clone(),
            iterator_results: self.iterator_results.clone(),
            sig: self.sig,
            names: self.names.clone(),
            literals: self.literals.clone(),
            locals: self.locals.clone(),
            expanding: self.expanding.clone(),
            spec: self.spec,
            responses: self.responses.clone(),
            iteration: self.iteration.clone(),
        };
        match name {
            "log" => {
                self.require_env(args.first().copied())?;
                if !args.get(1).is_some_and(|arg| literal(arg)) {
                    return Err("use log!(&env, \"literal message\", values...)".into());
                }
                for arg in &args[2..] {
                    scope.expr(arg, None)?.ty.wire_safe()?;
                }
            }
            "debug_assert" => {
                if !(args.len() == 1 || args.len() == 2 && literal(args[1])) {
                    return Err(
                        "use debug_assert!(condition) with an optional literal message".into(),
                    );
                }
                scope.expr(args[0], Some(&Ty::Bool))?;
            }
            _ => {
                scope.compare_assertion(name, args)?;
            }
        }
        Ok(Expr::void())
    }
}
