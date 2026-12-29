//! ToXdr takes self by value. The SDK blanket impl borrows that value
//! for IntoVal<Env, Val> and serializes exactly the resulting wire word.
use super::*;
use syn::Type;

impl Scope<'_> {
    pub(super) fn qualified_xdr(
        &mut self,
        c: &syn::ExprCall,
        path: &syn::ExprPath,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let parts = &path.path.segments;
        let op = parts.last().unwrap();
        if op.ident != "to_xdr" {
            return Ok(None);
        }
        let explicit_trait =
            parts.len() == 2 && parts[0].ident == "ToXdr" && parts[0].arguments.is_none();
        let ty = match &path.qself {
            Some(q)
                if (q.position == 0 && parts.len() == 1)
                    || (q.as_token.is_some() && explicit_trait) =>
            {
                (*q.ty).clone()
            }
            Some(_) => return Err("qualify to_xdr with the SDK ToXdr trait".into()),
            None if parts.len() >= 2 => owner(&path.path),
            _ => return Ok(None),
        };
        if !explicit_trait
            && self.defs.inherent.contains_key("to_xdr")
            && self
                .defs
                .names
                .parse(&ty)
                .ok()
                .as_ref()
                .and_then(Ty::data_name)
                .is_some_and(|id| {
                    self.defs.inherent["to_xdr"].contains_key(id)
                        && !self.defs.names.sdk_implementation("ToXdr", id)
                })
        {
            return Ok(None);
        }
        if !op.arguments.is_none() {
            return Err("to_xdr takes no method parameters".into());
        }
        count("to_xdr", c.args.len(), 2)?;
        let arg = &c.args[0];
        let env = &c.args[1];
        let value = if explicit_trait && path.qself.is_none() {
            self.require_env(Some(env))?;
            self.expr(arg, None)?
        } else {
            self.service_receiver("Env", env)?;
            let inferred = match &ty {
                Type::Path(p) => p.path.get_ident().map(ToString::to_string).filter(|id| {
                    matches!(id.as_str(), "Vec" | "Map" | "BytesN" | "Option" | "Result")
                        && !self.defs.types.contains_key(id)
                        && !self.defs.names.aliases.contains_key(id)
                }),
                _ => None,
            };
            // Do not infer over any written width or element type. The
            // source expression is checked before conversion to Val.
            let source = (inferred.is_none() && !matches!(ty, Type::Infer(_))).then_some(&ty);
            let value = self.qualified_input(&syn::parse_quote!(&(#arg)), source)?;
            if let Some(owner) = inferred {
                if self.reference_depth(arg) != 0
                    || matches!(
                        borrows::strip(arg),
                        E::Lit(syn::ExprLit {
                            lit: syn::Lit::ByteStr(_),
                            ..
                        })
                    )
                    || !matches!(
                        (owner.as_str(), &value.ty),
                        ("Vec", Ty::Vec(_))
                            | ("Map", Ty::Map(..))
                            | ("BytesN", Ty::BytesN(_))
                            | ("Option", Ty::Option(_) | Ty::LocalOption(_))
                            | ("Result", Ty::Result(..) | Ty::LocalResult(..))
                    )
                {
                    return Err(format!("{owner}::to_xdr needs a matching {owner} value"));
                }
            }
            if matches!(ty, Type::Reference(_)) && !qualified::shared_val(&value.ty) {
                return Err("to_xdr requires an owned array or Result".into());
            }
            value
        };
        if self.defs.sdk_extension("ToXdr", &value.ty) {
            self.service_receiver("Env", env)?;
            if self.reference_depth(arg) != 0 {
                return Err("a handwritten ToXdr takes an owned value".into());
            }
            let owner = value.ty.clone();
            return self.extension_body(&owner, "to_xdr", Some(value)).map(Some);
        }
        self.method(value, "to_xdr", vec![], hint).map(Some)
    }
}
