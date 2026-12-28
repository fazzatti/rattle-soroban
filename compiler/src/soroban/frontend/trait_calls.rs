//! Calls through the SDK's PRNG traits and their associated types.
//! A borrowed Prng is a lexical handle to the same host stream.
use super::*;
use sdk::Handle;

pub(super) fn trait_for(id: &str) -> Option<&'static str> {
    Some(match id {
        "gen" => "Gen",
        "gen_len" => "GenLen",
        "gen_range" => "GenRange",
        "fill" => "Fill",
        "shuffle" => "Shuffle",
        "to_shuffled" => "ToShuffled",
        _ => return None,
    })
}

impl Scope<'_> {
    fn local_random_name(&self, name: &str) -> bool {
        self.defs.names.local_traits.contains_key(name)
            && !self.defs.names.sdk_extensions.contains(name)
    }

    pub(super) fn random_trait(
        &mut self,
        c: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let E::Path(path) = c.func.as_ref() else {
            return Ok(None);
        };
        let parts = &path.path.segments;
        let method = parts.last().unwrap();
        let id = method.ident.to_string();
        let Some(tr) = trait_for(&id) else {
            return Ok(None);
        };
        if self.local_random_name(tr) {
            return Ok(None);
        }
        let explicit = if let Some(q) = &path.qself {
            if parts.len() != 1 + usize::from(q.as_token.is_some())
                || (q.as_token.is_some() && parts[0].ident != tr)
            {
                return Ok(None);
            }
            if parts.iter().any(|p| !p.arguments.is_none()) {
                return Err("put type arguments on the PRNG trait receiver".into());
            }
            let ty = self.random_type(&q.ty)?;
            if q.as_token.is_none() && !self.is_local_prng(&ty, tr) && ty.data_name().is_some() {
                return Ok(None);
            }
            Some(ty)
        } else {
            if parts.len() != 2 {
                return Ok(None);
            }
            let name = parts[0].ident.to_string();
            if name == tr {
                if !parts[0].arguments.is_none() {
                    return Err("put type arguments on the PRNG trait receiver".into());
                }
                None
            } else if matches!(
                (name.as_str(), id.as_str()),
                ("u64", "gen" | "gen_range") | ("BytesN", "gen") | ("Bytes", "gen_len")
            ) {
                Some(self.defs.names.parse(&conversions::owner(&path.path))?)
            } else {
                // Other Type::method calls already use the normal receiver
                // index. Only the SDK blanket impl has no declared body.
                if tr != "ToShuffled" {
                    return Ok(None);
                }
                let Ok(ty) = self.local_type(&conversions::owner(&path.path)) else {
                    return Ok(None);
                };
                if !self.shuffle_clone(&ty) {
                    return Ok(None);
                }
                Some(ty)
            }
        };
        if !method.arguments.is_none() {
            return Err("put type arguments on the PRNG trait receiver".into());
        }
        let generator = matches!(tr, "Gen" | "GenLen" | "GenRange");
        count(
            &format!("PRNG {id}"),
            c.args.len(),
            if tr == "Gen" { 1 } else { 2 },
        )?;
        let prng = &c.args[usize::from(!generator)];
        self.require_prng(prng)?;
        if tr == "ToShuffled" {
            let arg = &c.args[0];
            let value = self.expr(arg, explicit.as_ref())?;
            if value.ty.data_name().is_some() {
                if self.reference_depth(arg) == 0 {
                    return Err("ToShuffled expects a shared receiver".into());
                }
                return self.local_shuffled(value, prng).map(Some);
            }
            return self.method(value, &id, vec![], hint).map(Some);
        }
        let arg = c.args.get(usize::from(generator));
        self.random_call(&id, prng, arg, explicit, hint).map(Some)
    }

    fn require_prng(&self, e: &E) -> Res<()> {
        if !matches!(self.handle(e), Some(Handle::Service("prng"))) || !self.shared_service(e) {
            return Err("expected the current Env's PRNG".into());
        }
        Ok(())
    }

    pub(super) fn random_extension(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Expr>> {
        if m.method == "contains" {
            if let Some(Handle::PrngRange(bounds)) = self.handle(&m.receiver) {
                return self.prng_contains(m, &bounds).map(Some);
            }
        }
        if m.method == "to_shuffled"
            && m.args.len() == 1
            && self
                .trait_receiver(&m.receiver)
                .is_some_and(|ty| self.shuffle_clone(&ty))
        {
            self.require_prng(&m.args[0])?;
            let value = self.expr(&m.receiver, None)?;
            return self.local_shuffled(value, &m.args[0]).map(Some);
        }
        if m.method != "fill" || matches!(self.handle(&m.receiver), Some(Handle::Service("prng"))) {
            return Ok(None);
        }
        count("fill", m.args.len(), 1)?;
        self.require_prng(&m.args[0])?;
        let target = &m.receiver;
        self.random_fill(&syn::parse_quote!(&mut #target), None, &m.args[0])
            .map(Some)
    }
}
