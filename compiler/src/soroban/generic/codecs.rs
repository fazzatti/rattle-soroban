//! SDK conversion bounds keep the concrete second parameter. A conversion
//! to Val alone does not establish one to BytesN<N>, or the reverse.
use super::*;
use quote::ToTokens;

pub(super) struct Codec {
    id: syn::Ident,
    other: Type,
    // Bindings constrain the impl selected by the endpoint. Repeating
    // the same bound without a binding must not erase the constraint.
    errors: Vec<Type>,
}

impl Codec {
    fn fallible(&self) -> bool {
        self.id == "TryFromVal" || self.id == "TryIntoVal"
    }

    fn parse(segment: &syn::PathSegment) -> Option<(String, Self)> {
        let syn::PathArguments::AngleBracketed(g) = &segment.arguments else {
            return None;
        };
        let mut args = g.args.iter();
        let id = &segment.ident;
        let mut errors = vec![];
        let (key, other) = if id == "Borrow" {
            let (Some(Arg::Type(other)), None) = (args.next(), args.next()) else {
                return None;
            };
            (quote::quote!(#id<#other>).to_string(), other)
        } else {
            let (Some(Arg::Type(Type::Path(env))), Some(Arg::Type(other))) =
                (args.next(), args.next())
            else {
                return None;
            };
            if env.qself.is_some() || !env.path.is_ident("Env") {
                return None;
            }
            if let Some(extra) = args.next() {
                let Arg::AssocType(binding) = extra else {
                    return None;
                };
                if (id != "TryFromVal" && id != "TryIntoVal")
                    || binding.ident != "Error"
                    || binding.generics.is_some()
                    || args.next().is_some()
                {
                    return None;
                }
                errors.push(binding.ty.clone());
            }
            (quote::quote!(#id<Env,#other>).to_string(), other)
        };
        Some((
            key,
            Self {
                id: id.clone(),
                other: other.clone(),
                errors,
            },
        ))
    }

    // Only a selected impl can provide an associated type. In particular,
    // the blanket TryIntoVal can have a different error from TryFromVal
    // on the same owner, and neither follows from IntoVal alone.
    fn endpoint(&self, ty: &Ty, subst: &mut Substitution<'_>, defs: &Defs) -> Res<Type> {
        let mut other = self.other.clone();
        subst.visit_type_mut(&mut other);
        let other = defs.resolve_sdk_type(&other)?;
        let id = self.id.to_string();
        if !defs.sdk_target_bound(ty, &id, &other)? {
            let env = if id == "Borrow" { "" } else { "Env, " };
            return Err(format!(
                "{ty:?} does not implement {id}<{env}{}> for this helper",
                other.to_token_stream()
            ));
        }
        Ok(other)
    }

    fn error(&self, ty: &Ty, other: &Type, defs: &Defs) -> Res<Ty> {
        let owner = source_type(ty);
        let codec = &self.id;
        let projection = syn::parse_quote!(<#owner as #codec<Env, #other>>::Error);
        defs.names.parse(&defs.resolve_sdk_type(&projection)?)
    }
}

impl Parameters {
    pub(super) fn codec(&mut self, name: &str, segment: &syn::PathSegment) -> Option<()> {
        let (key, bound) = Codec::parse(segment)?;
        let codecs = self.codecs.entry(name.to_owned()).or_default();
        if let Some(existing) = codecs.get_mut(&key) {
            existing.errors.extend(bound.errors);
        } else {
            codecs.insert(key, bound);
        }
        Some(())
    }

    // Pinned SDK TryFromVal and TryIntoVal both require
    // Error: Debug + Into<soroban_sdk::Error>.
    // A qualified projection selects the exact direction and endpoint.
    // An unqualified one needs a unique provider of the associated item.
    pub(super) fn error_provider(&self, ty: &syn::TypePath) -> bool {
        let first = &ty.path.segments[0];
        let owner = if let Some(q) = &ty.qself {
            let Type::Path(t) = &*q.ty else { return false };
            if q.as_token.is_none() || t.qself.is_some() {
                return false;
            }
            let Some(name) = t.path.get_ident() else {
                return false;
            };
            name.to_string()
        } else {
            if !first.arguments.is_none() {
                return false;
            }
            first.ident.to_string()
        };
        let Some(bounds) = self.codecs.get(&owner) else {
            return false;
        };
        let chosen = if ty.qself.is_some() {
            Codec::parse(first)
                .filter(|(_, b)| b.errors.is_empty())
                .and_then(|(key, _)| bounds.get(&key))
                .filter(|b| b.fallible())
        } else {
            let mut matches = bounds.values().filter(|b| b.fallible());
            let first = matches.next();
            if self.local.contains_key(&owner) || matches.next().is_some() {
                return false;
            }
            first
        };
        chosen.is_some_and(|b| !self.kinds.contains_key(&b.id.to_string()))
    }

    // A call such as checked(&e, n).is_ok() has no return hint for E.
    // Infer a direct Error = E binding only when the owner and the other
    // endpoint are already known. Never infer either from the error. Each
    // round binds at least one new name or stops, including on a cycle.
    pub(in crate::soroban) fn infer_codec_errors(&mut self, defs: &Defs) -> Res<()> {
        while !self.inferred() {
            let mut found = vec![];
            for (name, bounds) in &self.codecs {
                let Some(Binding::Type(ty)) = self.values.get(name) else {
                    continue;
                };
                for bound in bounds.values() {
                    for error in bound.errors.iter().filter_map(simple) {
                        if self.kinds.get(&error) != Some(&false)
                            || self.values.contains_key(&error)
                            || self.unresolved(&bound.other)
                        {
                            continue;
                        }
                        let mut subst = Substitution(&self.values, self.projections(&defs.names)?);
                        let other = bound.endpoint(ty, &mut subst, defs)?;
                        found.push((error, bound.error(ty, &other, defs)?));
                    }
                }
            }
            if found.is_empty() {
                break;
            }
            // Two bounds can name the same E. Collect before assigning
            // so iteration order never silently picks one of them.
            for (name, ty) in found {
                self.assign(&name, Binding::Type(ty))?;
            }
        }
        Ok(())
    }

    pub(super) fn check_codecs(&self, name: &str, ty: &Ty, defs: &Defs) -> Res<()> {
        if let Some(bounds) = self.codecs.get(name) {
            for bound in bounds.values() {
                let mut subst = Substitution(&self.values, self.projections(&defs.names)?);
                let other = bound.endpoint(ty, &mut subst, defs)?;
                if !bound.errors.is_empty() {
                    // Resolve the real associated type, even for an unused
                    // helper input. The two directions can differ, and
                    // converting an error to Error does not prove equality.
                    let actual = bound.error(ty, &other, defs)?;
                    for expected in &bound.errors {
                        let mut expected = expected.clone();
                        subst.visit_type_mut(&mut expected);
                        let expected = defs.names.parse(&defs.resolve_sdk_type(&expected)?)?;
                        if expected != actual {
                            let id = &bound.id;
                            return Err(format!(
                                "{name} requires {id}<Env, {}>::Error = {expected:?}, found {actual:?}",
                                other.to_token_stream()
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    // Projections::lookup deliberately refuses to guess when two
    // TryFromVal endpoints could supply T::Error. Explicit projections
    // are substituted directly by the ordinary type visitor instead.
    pub(super) fn codec_projections(&self, projected: &mut parse::Projections) {
        for (name, bounds) in &self.codecs {
            if let Some(Binding::Type(ty)) = self.values.get(name) {
                for (key, bound) in bounds {
                    if bound.fallible() {
                        let owner = source_type(ty);
                        let id = &bound.id;
                        let mut other = bound.other.clone();
                        self.substitution().visit_type_mut(&mut other);
                        let error = syn::parse_quote!(<#owner as #id<Env, #other>>::Error);
                        projected.insert(name, key, BTreeMap::from([("Error".into(), error)]));
                    }
                }
            }
        }
    }

    pub(in crate::soroban) fn codec_parameter(&self, pattern: &Type) -> Option<String> {
        simple(plain(pattern)).filter(|name| self.codecs.contains_key(name))
    }

    // Inference uses the wire type. Match the original type at each direct
    // codec input before that information can be lost to specialization.
    pub(in crate::soroban) fn digest_arguments<'a>(
        &self,
        first: usize,
        supplied: Option<&syn::AngleBracketedGenericArguments>,
        inputs: impl Iterator<Item = (&'a Type, bool)>,
        defs: &Defs,
    ) -> Res<BTreeSet<String>> {
        let mut kinds = BTreeMap::new();
        if let Some(args) = supplied {
            for (name, arg) in self.order.iter().skip(first).zip(&args.args) {
                if let Arg::Type(ty) = arg {
                    if !matches!(ty, Type::Infer(_)) {
                        kinds.insert(name.clone(), parse::digest_annotation(ty, &defs.names));
                    }
                }
            }
        }
        let mut digests = BTreeSet::new();
        for (pattern, digest) in inputs {
            let Some(name) = self.codec_parameter(pattern) else {
                continue;
            };
            if kinds
                .insert(name.clone(), digest)
                .is_some_and(|previous| previous != digest)
            {
                return Err(format!(
                    "the Hash<32> or BytesN<32> source for {name} must match every argument"
                ));
            }
            if digest {
                digests.insert(name);
            }
        }
        if kinds
            .iter()
            .any(|(name, digest)| *digest && !digests.contains(name))
        {
            return Err("an explicit Hash<32> requires a direct SDK conversion parameter".into());
        }
        for name in &digests {
            // Hash derives Clone. Its IntoVal<Env, Val> also supplies the
            // SDK blanket ToXdr, without supplying FromXdr or Gen.
            if self
                .local
                .get(name)
                .into_iter()
                .flatten()
                .any(|id| id != "ToXdr")
                || self
                    .bounds
                    .get(name)
                    .into_iter()
                    .flatten()
                    .any(|b| !matches!(b.as_str(), "Clone" | "Sized"))
            {
                return Err(format!(
                    "Hash<32> does not implement the extra bounds on {name}"
                ));
            }
            for bound in self.codecs[name].values() {
                let mut other = bound.other.clone();
                Substitution(&self.values, self.projections(&defs.names)?)
                    .visit_type_mut(&mut other);
                let other = defs.resolve_sdk_type(&other)?;
                if bound.id != "IntoVal"
                    || !matches!(defs.names.parse(&other)?, Ty::Val | Ty::BytesN(32))
                {
                    return Err(format!(
                        "Hash<32> does not implement the requested {} bound for {}. Convert to BytesN<32> with .to_bytes() first",
                        bound.id, other.to_token_stream()
                    ));
                }
            }
        }
        Ok(digests)
    }

    // Inline through the same checked path as a handwritten Hash helper.
    // Keep explicit <T as IntoVal<...>> calls, local annotations and
    // returns in sync with the parameter before ordinary substitution.
    pub(in crate::soroban) fn specialize_digests(
        body: &mut parse::Body,
        digests: &BTreeSet<String>,
    ) {
        struct Replace<'a>(&'a BTreeSet<String>);
        impl VisitMut for Replace<'_> {
            fn visit_type_mut(&mut self, ty: &mut Type) {
                if simple(ty).is_some_and(|name| self.0.contains(&name)) {
                    *ty = syn::parse_quote!(Hash<32>);
                } else {
                    visit_mut::visit_type_mut(self, ty);
                }
            }
        }
        if !digests.is_empty() {
            let mut replace = Replace(digests);
            replace.visit_signature_mut(&mut body.sig);
            replace.visit_block_mut(&mut body.block);
        }
    }
}
