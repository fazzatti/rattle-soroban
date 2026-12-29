//! Local generic products use one concrete field layout at a time. The
//! declared order of fields governs type inference, while the source order
//! of each initializer governs evaluation. Neither creates an SDK type.
use super::*;
use generic::Parameters;
use quote::ToTokens;
use specialize::Input;
use syn::{ItemStruct, PathArguments, PathSegment};

impl<'a> Scope<'a> {
    pub(super) fn record_pattern(&self, path: &syn::Path, ty: &Ty) -> Res<bool> {
        let Some(name) = ty.data_name() else {
            return Ok(false);
        };
        if path.is_ident(name) {
            return Ok(true);
        }
        if path.segments.len() != 1 {
            return Ok(false);
        }
        let first = &path.segments[0];
        let id = first.ident.to_string();
        let names = &self.defs.names;
        if let Some(alias) = names.aliases.get(&id) {
            return Ok(first.arguments.is_none() && names.parse(alias)? == *ty);
        }
        if !matches!(ty, Ty::GenericRecord(_))
            || (first.ident != name && names.identity_alias(&id).as_deref() != Some(name))
        {
            return Ok(false);
        }
        if first.arguments.is_none() {
            return Ok(true);
        }
        let explicit: syn::Type = syn::Type::Path(syn::TypePath {
            qself: None,
            path: path.clone(),
        });
        Ok(&self.defs.names.parse(&explicit)? == ty)
    }

    fn template(&self, owner: &PathSegment) -> Res<Option<&'a ItemStruct>> {
        let names = &self.defs.names;
        let key = owner.ident.to_string();
        if let Some(alias) = names.aliases.get(&key) {
            if let Ty::GenericRecord(record) = names.parse(alias)? {
                return Ok(names.records.get(&record.name));
            }
        }
        let key = names.identity_alias(&key).unwrap_or(key);
        Ok(names.records.get(&key))
    }

    // A method's first parameters belong to the impl. Explicit arguments
    // in Entry::<u32>::project::<u64> must bind separate positions.
    pub(super) fn bind_owner(
        &self,
        params: &mut Parameters,
        generics: &syn::Generics,
        owner: &PathSegment,
    ) -> Res<()> {
        let names = &self.defs.names;
        if let Some(alias) = names.aliases.get(&owner.ident.to_string()) {
            if !owner.arguments.is_none() {
                return Err("a concrete owner alias does not accept type arguments".into());
            }
            let concrete = names.parse(alias)?;
            let args = concrete
                .generic_args()
                .ok_or("expected a generic record or enum alias")?;
            return params.prefix(args);
        }
        if let PathArguments::AngleBracketed(args) = &owner.arguments {
            params.explicit_at(args, 0..generics.params.len(), |t| names.parse(t))?;
        }
        Ok(())
    }

    fn product_parameters(
        &self,
        template: &ItemStruct,
        owner: &PathSegment,
        hint: Option<&Ty>,
    ) -> Res<Parameters> {
        let mut params = Parameters::in_scope(&template.generics, &self.defs.names)?;
        self.bind_owner(&mut params, &template.generics, owner)?;
        if let Some(Ty::GenericRecord(record)) = hint {
            if template.ident == record.name {
                params.prefix(&record.args)?;
            }
        }
        Ok(params)
    }

    pub(super) fn generic_literal(
        &mut self,
        e: &syn::ExprStruct,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        if self.defs.names.records.is_empty() || e.qself.is_some() || e.path.segments.len() != 1 {
            return Ok(None);
        }
        let owner = &e.path.segments[0];
        let Some(template) = self.template(owner)? else {
            return Ok(None);
        };
        if !matches!(&template.fields, syn::Fields::Named(_)) {
            return Err(format!("use a tuple constructor for {}", owner.ident));
        }
        let fields = e
            .fields
            .iter()
            .map(|field| (field.member.to_token_stream().to_string(), &field.expr))
            .collect();
        self.product(template, owner, fields, e.rest.as_deref(), hint)
            .map(Some)
    }

    pub(super) fn record_call(
        &mut self,
        c: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let E::Path(path) = &*c.func else {
            return Ok(None);
        };
        let segments = &path.path.segments;
        if self.defs.names.records.is_empty() || path.qself.is_some() || segments.len() > 2 {
            return Ok(None);
        }
        let owner = &segments[0];
        let Some(template) = self.template(owner)? else {
            return Ok(None);
        };
        if segments.len() == 2 {
            if segments[1].ident != "default"
                || !segments[1].arguments.is_none()
                || self
                    .defs
                    .inherent
                    .get("default")
                    .is_some_and(|m| m.contains_key(&template.ident.to_string()))
            {
                return Ok(None);
            }
            count("default", c.args.len(), 0)?;
            let params = self.product_parameters(template, owner, hint)?;
            let ty = params.instantiate_type(&template.ident, &self.defs.names)?;
            ty.valid(self.defs)?;
            return self.defs.default_value(&ty).map(Some);
        }
        if !matches!(&template.fields, syn::Fields::Unnamed(_)) || owner.ident != template.ident {
            return Err(format!(
                "use named fields or the original tuple constructor for {}",
                owner.ident
            ));
        }
        let fields = c
            .args
            .iter()
            .enumerate()
            .map(|(i, e)| (i.to_string(), e))
            .collect();
        self.product(template, owner, fields, None, hint).map(Some)
    }

    fn product(
        &mut self,
        template: &ItemStruct,
        owner: &PathSegment,
        fields: Vec<(String, &E)>,
        update: Option<&E>,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let mut params = self.product_parameters(template, owner, hint)?;
        let base = if let Some(expr) = update {
            if !matches!(borrows::strip(expr), E::Path(_)) {
                return Err("bind the struct update base to a local first".into());
            }
            let base = self.expr(expr, None)?;
            if let Ty::GenericRecord(record) = &base.ty {
                if template.ident == record.name {
                    params.prefix(&record.args)?;
                }
            }
            Some(base)
        } else {
            count(
                &template.ident.to_string(),
                fields.len(),
                template.fields.len(),
            )?;
            None
        };

        let mut types = template
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let key = f
                    .ident
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| i.to_string());
                (key, &f.ty)
            })
            .collect::<BTreeMap<_, _>>();
        let mut names = vec![];
        let mut patterns = vec![];
        let mut args = vec![];
        for (name, e) in fields {
            patterns.push(
                types
                    .remove(&name)
                    .ok_or_else(|| format!("unknown or duplicate field {name}"))?,
            );
            names.push(name);
            args.push(Input::Source(e));
        }
        let prepared = self
            .generic_inputs(&patterns, &args, &mut params)
            .map_err(|err| {
                // A deferred None may lack a hint because the fully inferred
                // layout is invalid. Prefer that declaration error when known.
                if params.inferred() {
                    if let Err(layout) = params.instantiate_type(&template.ident, &self.defs.names)
                    {
                        return layout;
                    }
                }
                err
            })?;
        let ty = params.instantiate_type(&template.ident, &self.defs.names)?;
        ty.valid(self.defs)?;
        let (layout, named) = self.defs.record_fields(&ty).unwrap();
        let mut values = vec![];
        for (key, value) in names.iter().zip(prepared.values) {
            let expected = &layout.iter().find(|(name, _)| key == name).unwrap().1;
            values.push(value.expect(expected)?);
        }
        if let Some(base) = base {
            let base = base.expect(&ty)?;
            for (name, _) in layout.iter() {
                if types.contains_key(name) {
                    values.push(self.project(base.clone(), name.clone())?);
                    names.push(name.clone());
                }
            }
        }
        if !named {
            names.clear();
        }
        Ok(Expr::call(Op::Pack(names), values, ty))
    }
}
