//! Concrete layouts for local generic records. A record keeps its full
//! instantiation, so different arguments are distinct even when two layouts
//! happen to contain the same fields. The SDK never sees these local types.
use super::*;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::soroban) struct Record {
    pub name: String,
    pub args: Vec<Binding>,
    fields: Vec<(String, Payload)>,
    pub named: bool,
}

impl Parameters {
    fn ordered(&self) -> Res<Vec<Binding>> {
        self.order
            .iter()
            .map(|name| {
                self.values.get(name).cloned().ok_or_else(|| {
                    format!("cannot infer {name}. Supply explicit generic arguments")
                })
            })
            .collect()
    }

    pub(in crate::soroban) fn prefix(&mut self, args: &[Binding]) -> Res<()> {
        for (index, arg) in args.iter().enumerate() {
            let name = self.order[index].clone();
            self.assign(&name, arg.clone())?;
        }
        Ok(())
    }

    pub(in crate::soroban) fn instantiate_type(
        &self,
        name: &syn::Ident,
        names: &types::Names,
    ) -> Res<Ty> {
        let input = source(name, &self.ordered()?);
        names.parse(&input)
    }
}

fn source(name: &syn::Ident, args: &[Binding]) -> Type {
    let args = arguments(args);
    syn::parse_quote!(#name #args)
}

pub(in crate::soroban) fn arguments(args: &[Binding]) -> syn::AngleBracketedGenericArguments {
    let args = args.iter().map(|arg| match arg {
        Binding::Type(t) => Arg::Type(source_type(t)),
        Binding::Number(n) => Arg::Const(syn::parse_quote!(#n)),
    });
    syn::parse_quote!(<#(#args),*>)
}

impl Record {
    pub fn layout(&self, owner: &Ty) -> Fields {
        self.fields
            .iter()
            .map(|(key, field)| (key.clone(), field.at(owner)))
            .collect()
    }

    pub fn values(&self) -> impl Iterator<Item = &Ty> {
        self.fields.iter().filter_map(|(_, field)| field.value())
    }

    pub fn source(&self) -> Type {
        source(
            &syn::Ident::new(&self.name, proc_macro2::Span::call_site()),
            &self.args,
        )
    }

    pub fn expand(
        template: &syn::ItemStruct,
        args: &syn::AngleBracketedGenericArguments,
        names: &types::Names,
        mut parse: impl FnMut(&Type) -> Res<Ty>,
    ) -> Res<Ty> {
        let mut params = Parameters::in_scope(&template.generics, names)?;
        params.explicit(args, &mut parse)?;
        let args = params.ordered()?;
        let mut fields = vec![];
        let mut replacement = params.substitution();
        for (i, f) in template.fields.iter().enumerate() {
            let key = f
                .ident
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| i.to_string());
            // Use the calling parser's budget. Starting a fresh expansion
            // here would allow a recursively defined record to loop.
            let field = Payload::resolve(&f.ty, &template.ident, &template.generics, |t| {
                let mut ty = t.clone();
                replacement.visit_type_mut(&mut ty);
                parse(&ty)
            })?;
            fields.push((key, field));
        }
        let named = matches!(template.fields, syn::Fields::Named(_));
        if named {
            fields.sort_by(|a, b| a.0.cmp(&b.0));
        }
        Ok(Ty::GenericRecord(Arc::new(Self {
            name: template.ident.to_string(),
            args,
            fields,
            named,
        })))
    }

    pub fn valid(&self, defs: &Defs) -> Res<()> {
        let template = &defs.names.records[&self.name];
        let mut params = Parameters::in_scope(&template.generics, &defs.names)?;
        params.prefix(&self.args)?;
        params.complete(defs)?;
        for ty in self.values() {
            ty.valid(defs)?;
        }
        Ok(())
    }

    pub fn copyable(&self, defs: &Defs) -> bool {
        defs.copies.contains(&self.name)
            && self.args.iter().all(|a| match a {
                Binding::Type(t) => copyable(t, defs),
                Binding::Number(_) => true,
            })
            && self
                .fields
                .iter()
                .all(|(_, field)| field.value().is_some_and(|t| copyable(t, defs)))
    }

    pub fn default_value(
        &self,
        defs: &Defs,
        ty: &Ty,
        mut child: impl FnMut(&Ty) -> Res<Expr>,
    ) -> Res<Expr> {
        if !defs.names.record_defaults.contains(&self.name) {
            return Err(format!("no derived default for {}", self.name));
        }
        let mut names = vec![];
        let mut values = vec![];
        for (name, field) in &self.fields {
            if matches!(field, Payload::BoxedSelf { optional: false }) {
                return Err("a recursive Box default needs a terminating variant".into());
            }
            if self.named {
                names.push(name.clone());
            }
            values.push(child(&field.at(ty))?);
        }
        Ok(Expr::call(Op::Pack(names), values, ty.clone()))
    }
}

// The layout is part of the type as well as its arguments. In particular
// Maybe<u32> and Maybe<i32> remain distinct even on their empty branch.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::soroban) struct Sum {
    pub name: String,
    pub args: Vec<Binding>,
    pub layout: parse::enums::Layout,
}

impl Sum {
    pub fn source(&self) -> Type {
        source(
            &syn::Ident::new(&self.name, proc_macro2::Span::call_site()),
            &self.args,
        )
    }

    pub fn expand(
        template: &parse::enums::Template,
        args: &syn::AngleBracketedGenericArguments,
        names: &types::Names,
        mut parse: impl FnMut(&Type) -> Res<Ty>,
    ) -> Res<Ty> {
        let mut params = Parameters::in_scope(&template.generics, names)?;
        params.explicit(args, &mut parse)?;
        let args = params.ordered()?;
        let mut replacement = params.substitution();
        let layout = template.resolve(|field| {
            let mut ty = field.clone();
            replacement.visit_type_mut(&mut ty);
            parse(&ty)
        })?;
        Ok(Ty::GenericEnum(Arc::new(Self {
            name: template.ident.to_string(),
            args,
            layout,
        })))
    }

    pub fn valid(&self, defs: &Defs) -> Res<()> {
        let template = &defs.names.local_enums[&self.name];
        let mut params = Parameters::in_scope(&template.generics, &defs.names)?;
        params.prefix(&self.args)?;
        params.complete(defs)?;
        for ty in self.layout.values() {
            ty.valid(defs)?;
        }
        Ok(())
    }
}
