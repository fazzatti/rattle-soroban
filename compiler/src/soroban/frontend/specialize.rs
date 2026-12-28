//! Demand-driven monomorphization. A new specialization joins the next
//! type-checking pass. Repeated calls share one ordinary Wasm function.
use super::*;
use generic::{Binding, Parameters};
use std::borrow::Cow;

// Source declarations already reserve __rattle_mono. A direct Rust
// call must never resolve through an implementation name from a prior pass.
const DIRECT: &str = "__rattle_monoDirect";

impl Signature {
    pub(super) fn rust_call(&self, id: &str, defs: &Defs) -> Res<Cow<'_, Self>> {
        if id.starts_with(DIRECT) {
            return Err("call the original contract method by its source name".into());
        }
        if !self.public || defs.contracts.is_empty() {
            return Ok(Cow::Borrowed(self));
        }
        // The same recursive normalization as a Rust let binding catches
        // tags inside tuples, records and enum variants. Vec and Map stay
        // lazy. A plain Val or another unchanged signature needs no extra body.
        let mut local = self.clone();
        for t in local
            .args
            .iter_mut()
            .map(|(_, t)| t)
            .chain([&mut local.ret])
        {
            *t = t.clone().local(defs);
        }
        if &local == self {
            return Ok(Cow::Borrowed(self));
        }
        local.public = false;
        Ok(Cow::Owned(local))
    }
}

#[derive(Default, Clone)]
pub(super) struct Instances {
    names: BTreeMap<(String, Vec<Binding>), String>,
    pending: Vec<(String, parse::Body, Signature)>,
    direct: BTreeMap<String, (String, Signature)>,
}

impl Instances {
    pub(super) fn rust_invoke(&mut self, id: &str, sig: Cow<'_, Signature>) -> Step {
        let Cow::Owned(local) = sig else {
            return Step::Invoke(id.to_owned());
        };
        let ordinal = self.direct.len();
        let (name, _) = self
            .direct
            .entry(id.to_owned())
            .or_insert_with(|| (format!("{DIRECT}{ordinal}"), local));
        Step::Invoke(name.clone())
    }

    pub fn install(&mut self, defs: &mut Defs, bodies: &mut Vec<parse::Body>) -> bool {
        // Copy only requested bodies, once per source method, even for
        // nested calls. The original export and its proof remain intact.
        // The caller verifies the internal body's actual effects under
        // the calling path, without assuming any of the export's rules.
        for (original, (name, sig)) in &self.direct {
            if defs.functions.contains_key(name) {
                continue;
            }
            let mut body = bodies
                .iter()
                .find(|b| b.sig.ident == original)
                .expect("an exported function has a body")
                .clone();
            body.sig.ident = syn::Ident::new(name, body.sig.ident.span());
            body.public = false;
            body.rules.clear();
            self.pending.push((original.clone(), body, sig.clone()));
        }
        if self.pending.is_empty() {
            return false;
        }
        for (template, body, sig) in self.pending.drain(..) {
            let name = body.sig.ident.to_string();
            if let Some(env) = defs.environments.get(&template) {
                defs.environments.insert(name.clone(), env.clone());
            }
            if body.view {
                defs.views.insert(name.clone());
            }
            defs.functions.insert(name, sig);
            bodies.push(body);
        }
        true
    }

    pub(super) fn specialize(
        &mut self,
        defs: &Defs,
        id: &str,
        p: Parameters,
    ) -> Res<(String, Signature)> {
        let key = (id.to_owned(), p.complete(defs)?);
        if let Some(name) = self.names.get(&key) {
            let sig = defs
                .functions
                .get(name)
                .or_else(|| {
                    self.pending
                        .iter()
                        .find(|(_, b, _)| b.sig.ident == name)
                        .map(|(_, _, s)| s)
                })
                .unwrap();
            return Ok((name.clone(), sig.clone()));
        }
        if self.names.len() >= 256 {
            return Err(
                "excessive specialization: a contract supports 256 generic instances".into(),
            );
        }
        let name = format!("__rattle_mono{}", self.names.len());
        let mut body = defs.templates[id].clone();
        p.instantiate(&mut body, &defs.names)?;
        defs.resolve_sdk_signature(&mut body.sig)?;
        body.sig.ident = syn::Ident::new(&name, body.sig.ident.span());
        let mut sig = parse::signature(&body.sig, false, &defs.names, !defs.contracts.is_empty())?;
        sig.local_records(defs);
        for (key, t) in &sig.args {
            if defs.storage.contains_key(key) {
                return Err(format!("argument shadows storage {key}"));
            }
            t.valid(defs)?;
        }
        sig.ret.valid(defs)?;
        self.names.insert(key, name.clone());
        self.pending.push((id.to_owned(), body, sig.clone()));
        Ok((name, sig))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Input<'a> {
    Source(&'a E),
    Value(&'a Expr),
    Receiver(&'a borrows::Place, &'a Expr),
}

pub(super) struct Prepared {
    pub values: Vec<Expr>,
    places: Vec<Option<borrows::Place>>,
    loans: Option<BTreeSet<u32>>,
    handles: BTreeMap<String, sdk::Handle>,
}

impl Scope<'_> {
    pub(super) fn specialized(
        &mut self,
        f: &E,
        args: &[Input],
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let E::Path(p) = f else { return Ok(None) };
        let segments = &p.path.segments;
        let last = segments.last().unwrap();
        if p.qself.is_some()
            || segments.len() > 2
            || (segments.len() == 2
                && !segments[0].arguments.is_none()
                && self
                    .defs
                    .names
                    .owner_generics(&segments[0].ident.to_string())
                    .is_none())
        {
            return Ok(None);
        }
        let name = last.ident.to_string();
        let mut ordered;
        let (id, mut args) = if segments.len() == 2 {
            let owner = segments[0].ident.to_string();
            ordered = args.to_vec();
            let id = match self.qualified_method(&format!("{owner}::{name}"), &mut ordered)? {
                Some(key) => key,
                None if self.owns(&owner, &name) => &name,
                _ => return Ok(None),
            };
            (id, ordered.as_slice())
        } else {
            if name.starts_with(parse::receivers::PREFIX) {
                return Err("call an inherent method through its type or receiver".into());
            }
            (name.as_str(), args)
        };
        if !self.defs.templates.contains_key(id)
            || self
                .defs
                .associated
                .get(id)
                .is_some_and(|owner| self.defs.sdk_explicit_method(owner, &name))
        {
            return Ok(None);
        }
        if self.defs.environments.contains_key(id) {
            let Some((Input::Source(env), rest)) = args.split_first() else {
                return Err(format!("{id} requires the caller's Env"));
            };
            self.require_env(Some(env))?;
            args = rest;
        }
        let params = match &last.arguments {
            syn::PathArguments::AngleBracketed(params) => Some(params),
            _ => None,
        };
        let owner = (segments.len() == 2).then(|| &segments[0]);
        self.generic_call(id, owner, params, args, hint).map(Some)
    }

    pub(super) fn generic_call(
        &mut self,
        id: &str,
        owner: Option<&syn::PathSegment>,
        params: Option<&syn::AngleBracketedGenericArguments>,
        args: &[Input],
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let template = &self.defs.templates[id];
        let sig = &template.sig;
        count(id, args.len(), sig.inputs.len())?;
        let mut parameters = Parameters::in_scope(&sig.generics, &self.defs.names)?;
        let owner_params = self
            .defs
            .associated
            .get(id)
            .and_then(|name| self.defs.names.owner_generics(name));
        if let (Some(generics), Some(owner)) = (owner_params, owner) {
            self.bind_owner(&mut parameters, generics, owner)?;
        }
        let first = owner_params.map_or(0, |g| g.params.len());
        let supplied = params
            .map(|p| template.callbacks.arguments(p, first))
            .transpose()?;
        if let Some(args) = &supplied {
            parameters.explicit_at(args, first..sig.generics.params.len(), |t| {
                if parse::digest_annotation(t, &self.defs.names) {
                    Ok(Ty::BytesN(32))
                } else {
                    self.defs.names.parse(t)
                }
            })?;
        }
        if let (syn::ReturnType::Type(_, out), Some(t)) = (&sig.output, hint) {
            let named = self.defs.record_shape(t, false);
            parameters.infer(out, named.as_ref().unwrap_or(t), &self.defs.names)?;
        }
        let patterns = sig
            .inputs
            .iter()
            .map(|p| match p {
                syn::FnArg::Typed(arg) => Ok(&*arg.ty),
                _ => Err("generic helpers require named arguments".to_owned()),
            })
            .collect::<Res<Vec<_>>>()?;
        let captures = self.prepare_callbacks(template, args, &mut parameters)?;
        let sources = captures.inputs(args);
        let Prepared {
            values,
            places,
            loans,
            mut handles,
        } = self.prepare_inputs(&patterns, &sources, &mut parameters, Some(template))?;
        let loans =
            loans.or_else(|| (!template.callbacks.slots.is_empty()).then(|| self.loaned.clone()));
        if loans.is_some() && !parameters.inferred() {
            self.infer_callback_outputs(template, &captures, &mut parameters)?;
        }
        parameters.infer_codec_errors(self.defs)?;
        let digests = parameters.digest_arguments(
            first,
            supplied.as_ref(),
            patterns
                .iter()
                .copied()
                .zip(values.iter().map(|v| self.is_digest(v))),
            self.defs,
        )?;
        // Mutable references and trusted digest types never escape into
        // an ordinary instantiated function with only a wire signature.
        let loans = loans.or_else(|| (!digests.is_empty()).then(|| self.loaned.clone()));
        if let Some(loans) = loans {
            parameters.complete(self.defs)?;
            let mut body = template.clone();
            Parameters::specialize_digests(&mut body, &digests);
            parameters.instantiate(&mut body, &self.defs.names)?;
            self.defs.resolve_sdk_signature(&mut body.sig)?;
            handles.extend(self.check_callbacks(&body, captures)?);
            let mut helper =
                Helper::parse(&body, &self.defs.names, !self.defs.contracts.is_empty())?
                    .ok_or("expected a borrowed, callable or digest generic input")?;
            helper.signature.local_records(self.defs);
            helper.signature.ret.valid(self.defs)?;
            let mut inputs = vec![];
            for ((place, value), (_, ty)) in
                places.into_iter().zip(values).zip(&helper.signature.args)
            {
                ty.valid(self.defs)?;
                inputs.push((place, self.coerce_presence(value, ty)?));
            }
            let reserved = match args.first() {
                Some(Input::Receiver(place, _)) => Some(place.slot),
                _ => None,
            };
            return self.inline_helper(id, &helper, inputs, loans, reserved, handles);
        }
        let (name, sig) = self.instances.specialize(self.defs, id, parameters)?;
        let mut code = Vec::new();
        for (value, (_, ty)) in values.into_iter().zip(&sig.args) {
            code.extend(self.coerce_presence(value, ty)?.code);
        }
        code.push(Step::Invoke(name));
        Ok(Expr { ty: sig.ret, code })
    }

    // Both record construction and helper calls solve type parameters
    // from the provided inputs without evaluating an expression twice.
    pub(super) fn generic_inputs(
        &mut self,
        patterns: &[&syn::Type],
        args: &[Input],
        parameters: &mut Parameters,
    ) -> Res<Prepared> {
        self.prepare_inputs(patterns, args, parameters, None)
    }

    fn prepare_inputs(
        &mut self,
        patterns: &[&syn::Type],
        args: &[Input],
        parameters: &mut Parameters,
        template: Option<&parse::Body>,
    ) -> Res<Prepared> {
        let private_call = template.is_some();
        let mut handles = BTreeMap::new();
        let mut values = vec![None; args.len()];
        let mut places = vec![None; args.len()];
        let mut loans = None;
        let mut deferred = Vec::new();
        for (i, (arg, &pattern)) in args.iter().zip(patterns).enumerate() {
            if let Some(parameter) = template.and_then(|t| t.handles.get(&i)) {
                let Input::Source(e) = arg else {
                    return Err("pass an SDK handle directly to this helper".into());
                };
                loans.get_or_insert_with(|| self.loaned.clone());
                values[i] = Some(self.capture_typed_handle(
                    parameter,
                    e,
                    &mut handles,
                    Some(parameters),
                )?);
                continue;
            }
            let exclusive = matches!(pattern, syn::Type::Reference(r) if r.mutability.is_some());
            let value = match arg {
                Input::Source(e) if exclusive => {
                    let (place, value) = self.mutable_place(e)?;
                    loans.get_or_insert_with(|| self.loaned.clone());
                    self.loaned.insert(place.slot);
                    places[i] = Some(place);
                    value
                }
                Input::Receiver(place, value) => {
                    loans.get_or_insert_with(|| self.loaned.clone());
                    places[i] = Some((*place).clone());
                    (*value).clone()
                }
                Input::Value(_) if exclusive => {
                    return Err("pass a mutable place to a generic helper".into())
                }
                Input::Source(e) => {
                    let hint = parameters.argument(pattern, self.defs);
                    // Only pure literals can move past a later argument for
                    // inference. Preserve all other evaluation in source order.
                    if hint.is_none() && untyped(e) {
                        deferred.push((i, *e, pattern));
                        continue;
                    }
                    // A concrete private argument expects a Rust value even
                    // when its named type came from an explicit turbofish.
                    let local = hint
                        .as_ref()
                        .and_then(|ty| self.defs.record_shape(ty, true));
                    let expected = if private_call {
                        local.as_ref().or(hint.as_ref())
                    } else {
                        hint.as_ref()
                    };
                    let value = self.expr(e, expected)?;
                    if private_call
                        && self.is_digest(&value)
                        && parameters.codec_parameter(pattern).is_some()
                        && matches!(pattern, syn::Type::Reference(_))
                            != (self.reference_depth(e) > 0)
                    {
                        return Err(
                            "match the Hash<32> borrow to the helper's conversion parameter".into(),
                        );
                    }
                    value
                }
                Input::Value(v) => (*v).clone(),
            };
            let pattern = match pattern {
                syn::Type::Reference(r) if exclusive => &*r.elem,
                ty => ty,
            };
            // The extra local discriminants are an implementation detail.
            // Type inference and specialization use the original name.
            let named = self.defs.record_shape(&value.ty, false);
            let actual = if private_call {
                named.as_ref().unwrap_or(&value.ty)
            } else {
                &value.ty
            };
            parameters.infer(pattern, actual, &self.defs.names)?;
            values[i] = Some(value);
        }
        for (i, e, pat) in deferred {
            let hint = parameters.argument(pat, self.defs);
            let value = self.expr(e, hint.as_ref())?;
            parameters.infer(pat, &value.ty, &self.defs.names)?;
            values[i] = Some(value);
        }
        Ok(Prepared {
            values: values.into_iter().map(Option::unwrap).collect(),
            places,
            loans,
            handles,
        })
    }
}

fn untyped(e: &E) -> bool {
    match e {
        E::Lit(syn::ExprLit {
            lit: syn::Lit::Int(n),
            ..
        }) => n.suffix().is_empty(),
        E::Unary(u) => untyped(&u.expr),
        E::Paren(p) => untyped(&p.expr),
        E::Path(p) => p.path.is_ident("None"),
        _ => false,
    }
}
