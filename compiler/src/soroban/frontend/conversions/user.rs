//! Invoke ordinary source bodies selected by the SDK conversion traits.
//! Never infer a second implementation by erasing a local type to Val.
use super::*;

impl Defs {
    // Topics and ConstructorArgs are separate marker traits with the
    // same supertrait. Check either declaration even when no call uses it.
    pub(in crate::soroban) fn validate_argument_markers(&self) -> Res<()> {
        self.validate_codec_overlap()?;
        let wire = Ty::Vec(Box::new(Ty::Val));
        for id in ["Topics", "ConstructorArgs"] {
            if self.names.sdk_extensions.contains(id) {
                for name in self.names.local_traits[id].keys() {
                    let t = self.names.record(name);
                    if self.conversion(&t, &wire, "into_val").is_none()
                        && !self.generic_marker_conversion(name, &wire)
                    {
                        return Err(format!("{name} needs IntoVal<Env, Vec<Val>> for {id}"));
                    }
                }
            }
        }
        Ok(())
    }

    pub(in crate::soroban::frontend) fn uses_argument_marker(&self, ty: &Ty, id: &str) -> bool {
        ty.data_name()
            .is_some_and(|name| self.names.sdk_implementation(id, name))
    }

    pub(in crate::soroban::frontend) fn conversion(
        &self,
        from: &Ty,
        to: &Ty,
        op: &str,
    ) -> Option<&str> {
        self.conversions
            .get(from)
            .and_then(|p| p.get(to))
            .and_then(|s| s.get(op))
            .map(String::as_str)
            .or_else(|| self.generic_conversion(from, to, op).map(|(id, _)| id))
    }

    pub(in crate::soroban::frontend) fn val_encoder(&self, ty: &Ty) -> bool {
        self.conversion(ty, &Ty::Val, "into_val").is_some()
    }

    pub(in crate::soroban::frontend) fn val_decoder(&self, ty: &Ty) -> bool {
        self.conversion(&Ty::Val, ty, "try_from_val").is_some()
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn marked_arguments(&mut self, value: Expr) -> Res<Expr> {
        self.user_conversion("into_val", value, Ty::Vec(Box::new(Ty::Val)))
    }

    pub(super) fn user_conversion(&mut self, op: &str, source: Expr, target: Ty) -> Res<Expr> {
        let from = &source.ty;
        // A private invocation passes its Rust value once, even when the
        // conversion rejects it or the caller immediately unwraps the result.
        let direct = self
            .defs
            .conversions
            .get(from)
            .and_then(|pairs| pairs.get(&target))
            .and_then(|ops| ops.get(op));
        let (name, ty) = if let Some(id) = direct {
            (id.clone(), self.defs.functions[id].ret.clone())
        } else if let Some((id, p)) = self.defs.generic_conversion(from, &target, op) {
            let error = self.defs.template_error(id, &p)?;
            let expected = if let Some(err) = error {
                target.clone().outcome(Some(&err), self.defs)
            } else {
                target.clone()
            };
            let (name, sig) = self.instances.specialize(self.defs, id, p)?;
            if !matches!(sig.args.as_slice(),[(_,t)] if t==from)
                || sig.ret != expected.local(self.defs)
            {
                return Err(format!(
                    "invalid specialized SDK conversion {op} from {from:?} to {target:?}"
                ));
            }
            (name, sig.ret)
        } else {
            return Err(format!(
                "no SDK {op} implementation from {from:?} to {target:?} (missing or ambiguous)"
            ));
        };
        let mut code = source.code;
        code.push(Step::Invoke(name));
        let reply = Expr { code, ty };
        if op != "borrow"
            && !op.starts_with("try_")
            && self
                .defs
                .conversion(from, &target, "try_from_val")
                .is_some()
        {
            // The SDK blanket FromVal uses unwrap_optimized. Match the
            // independent success flag even when Ok contains Void or Error.
            return self.method(reply, "unwrap", vec![], Some(&target));
        }
        Ok(reply)
    }
}
