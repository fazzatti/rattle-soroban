//! Construct and update private enum values without creating SDK symbols
//! or UDT entries. A type alias or an explicit owner binds the same
//! parameters as the payloads and the expected type at the call site.
use super::*;
use generic::{Parameters, Payload};
use parse::enums::{Layout, Shape, Template, Variant};
use quote::ToTokens;
use specialize::Input;
use syn::{Path, PathArguments};

pub(super) struct Case<'a> {
    pub owner: &'a str,
    pub name: &'a str,
    pub layout: &'a Layout,
    pub variant: &'a Variant,
}

pub(super) fn field(value: &Expr, index: usize, ty: &Payload) -> Expr {
    Expr::call(
        Op::Field((index + 1).to_string()),
        vec![value.clone()],
        ty.at(&value.ty),
    )
}

impl<'a> Scope<'a> {
    pub(super) fn scalar_enum(&self, ty: &Ty) -> bool {
        self.defs
            .enum_layout(ty)
            .is_some_and(|layout| layout.scalar)
    }

    // Resolve an enum alias before applying constructor arguments. For
    // inferred aliases, only a one-to-one parameter mapping is unambiguous.
    fn enum_owner(&self, path: &Path) -> Res<Option<(&'a Template, Option<Ty>)>> {
        let owner = &path.segments[0];
        let names = &self.defs.names;
        let id = owner.ident.to_string();
        if let Some(template) = names.local_enums.get(&id) {
            return Ok(Some((template, None)));
        }
        let alias = if let Some(ty) = names.aliases.get(&id) {
            names.parse(ty)?
        } else if names.parameterized.contains_key(&id) {
            if owner.arguments.is_none() {
                return Ok(names
                    .identity_alias(&id)
                    .and_then(|base| names.local_enums.get(&base))
                    .map(|template| (template, None)));
            }
            let ty: syn::Type = syn::parse_quote!(#owner);
            names.parse(&ty)?
        } else {
            return Ok(None);
        };
        Ok(alias
            .data_name()
            .and_then(|name| names.local_enums.get(name))
            .map(|t| (t, Some(alias))))
    }

    fn enum_parameters(
        &self,
        path: &Path,
        hint: Option<&Ty>,
    ) -> Res<Option<(&'a Template, Parameters)>> {
        if path.segments.len() != 2 || self.defs.names.local_enums.is_empty() {
            return Ok(None);
        }
        let Some((template, alias)) = self.enum_owner(path)? else {
            return Ok(None);
        };
        let id = path.segments[1].ident.to_string();
        let default = id == "default"
            && !self
                .defs
                .inherent
                .get(&id)
                .is_some_and(|v| v.contains_key(&template.ident.to_string()));
        if !template.layout.cases.contains_key(&id) && !default {
            return Ok(None);
        }
        let mut params = Parameters::in_scope(&template.generics, &self.defs.names)?;
        let owner = &path.segments[0];
        let variant = &path.segments[1];
        if let Some(alias) = &alias {
            if !variant.arguments.is_none()
                || (!owner.arguments.is_none()
                    && self
                        .defs
                        .names
                        .aliases
                        .contains_key(&owner.ident.to_string()))
            {
                return Err("use the concrete arguments of this enum alias".into());
            }
            if let Some(args) = alias.generic_args() {
                params.prefix(args)?;
            }
        } else {
            let arguments = match (&owner.arguments, &variant.arguments) {
                (PathArguments::None, a) | (a, PathArguments::None) => a,
                _ => return Err("supply enum type arguments only once".into()),
            };
            if let PathArguments::AngleBracketed(args) = arguments {
                params.explicit(args, |t| self.defs.names.parse(t))?;
            }
        }
        if let Some(Ty::GenericEnum(sum)) = hint {
            if template.ident == sum.name {
                params.prefix(&sum.args)?;
            }
        }
        Ok(Some((template, params)))
    }

    pub(super) fn pattern_case<'b>(&self, path: &Path, value: &'b Ty) -> Res<Option<Case<'b>>>
    where
        'a: 'b,
    {
        let Some((template, _)) = self.enum_parameters(path, Some(value))? else {
            return Ok(None);
        };
        let owner = value.data_name().unwrap();
        if template.ident != owner {
            return Ok(None);
        }
        let layout = self.defs.enum_layout(value).unwrap();
        let key = path.segments[1].ident.to_string();
        Ok(layout
            .cases
            .get_key_value(&key)
            .map(|(name, variant)| Case {
                owner,
                name,
                layout,
                variant,
            }))
    }

    pub(super) fn enum_constructor(&mut self, e: &E, hint: Option<&Ty>) -> Res<Option<Expr>> {
        let path = match e {
            E::Path(p) if p.qself.is_none() => &p.path,
            E::Call(c) => match c.func.as_ref() {
                E::Path(p) if p.qself.is_none() => &p.path,
                _ => return Ok(None),
            },
            E::Struct(s) if s.qself.is_none() => &s.path,
            _ => return Ok(None),
        };
        let Some((template, mut params)) = self.enum_parameters(path, hint)? else {
            return Ok(None);
        };
        let name = path.segments[1].ident.to_string();
        let defs = self.defs;
        let target = |params: &Parameters| -> Res<Ty> {
            if template.generics.params.is_empty() {
                return Ok(Ty::LocalEnum(template.ident.to_string()));
            }
            let ty = params.instantiate_type(&template.ident, &defs.names)?;
            ty.valid(defs)?;
            Ok(ty)
        };
        let Some(case) = template.layout.cases.get(&name) else {
            if !matches!(e,E::Call(c) if c.args.is_empty()) {
                return Err("expected default()".into());
            }
            return self.defs.default_value(&target(&params)?).map(Some);
        };
        let id = format!("{}::{name}", template.ident);
        let mut order = vec![];
        let mut args = vec![];
        match (case.shape, e) {
            (Shape::Unit, E::Path(_)) => {}
            (Shape::Tuple, E::Call(c)) => {
                count(&id, c.args.len(), case.fields.len())?;
                order.extend(0..c.args.len());
                args.extend(c.args.iter().map(Input::Source));
            }
            (Shape::Record, E::Struct(s)) if s.rest.is_none() => {
                count(&id, s.fields.len(), case.fields.len())?;
                let mut seen = BTreeSet::new();
                for field in &s.fields {
                    let key = field.member.to_token_stream().to_string();
                    let index = case
                        .fields
                        .iter()
                        .position(|(name, _)| name == &key)
                        .ok_or_else(|| format!("unknown field {id}.{key}"))?;
                    if !seen.insert(index) {
                        return Err(format!("duplicate field {id}.{key}"));
                    }
                    order.push(index);
                    args.push(Input::Source(&field.expr));
                }
            }
            (_, E::Struct(_)) => {
                return Err(format!(
                    "expected a record variant without update syntax for {id}"
                ))
            }
            _ => return Err(format!("use the declared constructor shape of {id}")),
        }
        // A fully specified owner must be valid before payload inference.
        // Otherwise an invalid declaration can hide behind an untyped None.
        let explicit = params.inferred().then(|| target(&params)).transpose()?;
        let patterns = order.iter().map(|&i| &case.fields[i].1).collect::<Vec<_>>();
        let prepared = self.generic_inputs(&patterns, &args, &mut params)?;
        let ty = match explicit {
            Some(ty) => ty,
            None => target(&params)?,
        };
        let layout = self.defs.enum_layout(&ty).unwrap();
        let concrete = &layout.cases[&name];
        // Evaluate field expressions in source order even if the literal
        // writes them in a different order from the declaration.
        let mut code = vec![];
        let mut values = vec![None; order.len()];
        for (index, value) in order.into_iter().zip(prepared.values) {
            let field = value.expect(&concrete.fields[index].1.at(&ty))?;
            values[index] = Some(self.save(field, &mut code));
        }
        let fields = values.into_iter().map(Option::unwrap).collect();
        Ok(Some(pattern::append(
            code,
            layout.pack(&ty, concrete, fields),
        )))
    }

    // Each write uses the current owner. Updating two disjoint bindings
    // in one arm keeps the first write when rebuilding the second.
    pub(super) fn replace_payload(
        &self,
        base: Expr,
        name: &str,
        index: usize,
        value: Expr,
    ) -> Expr {
        let layout = self.defs.enum_layout(&base.ty).unwrap();
        let case = &layout.cases[name];
        let values = case
            .fields
            .iter()
            .enumerate()
            .map(|(i, (_, ty))| {
                if i == index {
                    value.clone()
                } else {
                    field(&base, i, ty)
                }
            })
            .collect();
        layout.pack(&base.ty, case, values)
    }
}
