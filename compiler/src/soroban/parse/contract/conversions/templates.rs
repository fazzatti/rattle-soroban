//! Private codecs on an instantiated Rust owner. Match the full local type
//! before asking for a guest value. In particular, two encodings may have
//! identical layouts while differing in argument type or const parameter.
use super::*;
use generic::Parameters;
use quote::ToTokens;
use std::cell::RefCell;

pub(in crate::soroban) struct Template {
    active: RefCell<BTreeSet<Vec<generic::Binding>>>,
    id: String,
    selectors: &'static [&'static str],
    record: String,
    input: bool,
    generics: syn::Generics,
    other: syn::Type,
    error: Option<syn::Type>,
}

fn head(ty: &syn::Type, g: &syn::Generics, names: &types::Names) -> Option<String> {
    let syn::Type::Path(t) = ty else { return None };
    let seg = t.path.segments.last().unwrap();
    let name = seg.ident.to_string();
    let record = names.identity_alias(&name).unwrap_or(name);
    let declared = names.owner_generics(&record)?;
    let syn::PathArguments::AngleBracketed(args) = &seg.arguments else {
        return None;
    };
    if declared.params.len() != g.params.len() || args.args.len() != g.params.len() {
        return None;
    }
    for ((arg, param), slot) in args.args.iter().zip(&g.params).zip(&declared.params) {
        let key = match (param, slot) {
            (syn::GenericParam::Type(t), syn::GenericParam::Type(_)) => &t.ident,
            (syn::GenericParam::Const(c), syn::GenericParam::Const(s))
                if c.ty.to_token_stream().to_string() == s.ty.to_token_stream().to_string() =>
            {
                &c.ident
            }
            _ => return None,
        };
        if !matches!(arg, syn::GenericArgument::Type(syn::Type::Path(t)) if t.path.is_ident(key)) {
            return None;
        }
    }
    Some(record)
}

impl Template {
    pub(super) fn register(decl: Declaration, defs: &mut Defs, id: String) -> Res<Box<Body>> {
        let method = decl.methods[0];
        let g = &decl.body.sig.generics;
        Parameters::in_scope(g, &defs.names)?;
        let (from, to) = if method == "borrow" || method.ends_with("into_val") {
            (decl.owner, decl.parameter)
        } else {
            (decl.parameter, decl.owner)
        };
        // As in the inherent receiver path, one private record must bind
        // every type and const parameter in order. The opposite endpoint
        // may depend on them, as in IntoVal<Env, T> for Wrapper<T>.
        let (record, input, other) = if let Some(key) = head(&from, g, &defs.names) {
            (key, true, to)
        } else if let Some(key) = head(&to, g, &defs.names) {
            (key, false, from)
        } else {
            return Err("use a concrete private SDK conversion or bind each parameter on the local type in order".into());
        };
        let new = Self {
            active: Default::default(),
            id: id.clone(),
            selectors: decl.methods,
            record,
            input,
            generics: g.clone(),
            other,
            error: decl.error,
        };
        for prior in &defs.codec_templates {
            if prior.record == new.record
                && prior.input == new.input
                && prior.other.to_token_stream().to_string()
                    == new.other.to_token_stream().to_string()
                && prior.selectors.iter().any(|s| new.selectors.contains(s))
            {
                return Err(format!(
                    "conflicting SDK conversion {method} for {}",
                    new.record
                ));
            }
        }
        let mut body = decl.body;
        let sig = &mut body.sig;
        if !matches!(sig.inputs.first(),Some(syn::FnArg::Typed(a))
            if matches!(a.ty.as_ref(),syn::Type::Reference(r) if r.mutability.is_none()
                && matches!(r.elem.as_ref(),syn::Type::Path(t) if t.path.is_ident("Env"))))
            || sig.inputs.len() != 2
            || !matches!(sig.inputs.last(),Some(syn::FnArg::Typed(a))
                if matches!(a.ty.as_ref(),syn::Type::Reference(r) if r.mutability.is_none()))
        {
            return Err(format!("{method} needs &Env and a shared input"));
        }
        defs.codec_templates.push(new);
        rename(&mut body, &id);
        Ok(body)
    }

    fn bind(&self, defs: &Defs, from: &Ty, to: &Ty) -> Option<Parameters> {
        let (owner, other) = if self.input { (from, to) } else { (to, from) };
        if owner.data_name() != Some(self.record.as_str()) {
            return None;
        }
        let args = owner.generic_args()?;
        let mut p = Parameters::in_scope(&self.generics, &defs.names).ok()?;
        p.prefix(args).ok()?;
        let typed = self.resolve(args, || {
            p.complete(defs).ok()?;
            p.argument(&self.other, defs)
        })?;
        (typed == *other).then_some(p)
    }

    // A projected error may itself name an instance of this codec.
    // Nested wrappers are valid. Reentering the same instantiation is not.
    fn resolve<T>(&self, args: &[generic::Binding], f: impl FnOnce() -> Option<T>) -> Option<T> {
        let mut active = self.active.borrow_mut();
        if active.len() >= 16 || !active.insert(args.to_vec()) {
            return None;
        }
        drop(active);
        let result = f();
        self.active.borrow_mut().remove(args);
        result
    }

    fn error(&self, defs: &Defs, p: &Parameters) -> Res<Option<Ty>> {
        let Some(template) = &self.error else {
            return Ok(None);
        };
        let key = p.complete(defs)?;
        let t = self
            .resolve(&key, || p.argument(template, defs))
            .ok_or_else(|| "unresolved SDK conversion error type".to_string())?;
        if !t.sdk_conversion_error(defs) {
            return Err("an SDK conversion error must convert into soroban_sdk::Error".into());
        }
        Ok(Some(t))
    }

    fn supplies(&self, name: &str, input: bool, dest: &Ty, selector: &str, defs: &Defs) -> bool {
        self.record == name
            && self.input == input
            && self.selectors.contains(&selector)
            && defs.names.parse(&self.other).as_ref() == Ok(dest)
    }
}

impl Defs {
    pub(in crate::soroban) fn no_user_conversions(&self) -> bool {
        self.conversions.is_empty() && self.codec_templates.is_empty()
    }

    pub(in crate::soroban) fn has_generic_val_impl(&self, name: &str, selector: &str) -> bool {
        let input = selector == "into_val";
        self.codec_templates
            .iter()
            .any(|c| c.supplies(name, input, &Ty::Val, selector, self))
            || self.conversions.iter().any(|(from, pairs)| {
                pairs.iter().any(|(to, methods)| {
                    let (owner, other) = if input { (from, to) } else { (to, from) };
                    owner.data_name() == Some(name)
                        && owner.generic_args().is_some()
                        && other == &Ty::Val
                        && methods.contains_key(selector)
                })
            })
    }

    pub(in crate::soroban) fn generic_marker_conversion(&self, name: &str, wire: &Ty) -> bool {
        self.codec_templates
            .iter()
            .any(|c| c.supplies(name, true, wire, "into_val", self))
    }

    pub(in crate::soroban) fn has_conversion_pair(&self, from: &Ty, to: &Ty) -> bool {
        self.conversions
            .get(from)
            .is_some_and(|p| p.contains_key(to))
            || self
                .codec_templates
                .iter()
                .any(|template| template.bind(self, from, to).is_some())
    }

    pub(in crate::soroban) fn generic_conversion(
        &self,
        from: &Ty,
        to: &Ty,
        selector: &str,
    ) -> Option<(&str, Parameters)> {
        let mut matching = self.codec_templates.iter().filter_map(|t| {
            if !t.selectors.contains(&selector) {
                return None;
            }
            t.bind(self, from, to).map(|p| (t.id.as_str(), p))
        });
        // Do not use declaration order to break a tie between two
        // dependent target types which happen to coincide here.
        let first = matching.next()?;
        matching.next().is_none().then_some(first)
    }

    pub(in crate::soroban) fn conversion_error(
        &self,
        from: &Ty,
        to: &Ty,
        selector: &str,
    ) -> Option<Ty> {
        if let Some(id) = self
            .conversions
            .get(from)
            .and_then(|p| p.get(to))
            .and_then(|s| s.get(selector))
        {
            return self.conversion_errors.get(id).cloned();
        }
        let (id, p) = self.generic_conversion(from, to, selector)?;
        self.template_error(id, &p).ok().flatten()
    }

    pub(in crate::soroban) fn template_error(&self, id: &str, p: &Parameters) -> Res<Option<Ty>> {
        self.codec_templates
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .error(self, p)
    }

    pub(in crate::soroban) fn validate_codec_overlap(&self) -> Res<()> {
        // Check both declaration orders, even if the conflicting method
        // is never called by this contract.
        for (from, pairs) in &self.conversions {
            for (to, methods) in pairs {
                for op in methods.keys() {
                    if self.codec_templates.iter().any(|template| {
                        template.selectors.contains(op) && template.bind(self, from, to).is_some()
                    }) {
                        return Err(format!(
                            "conflicting SDK conversion {op} from {from:?} to {to:?}"
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}
