//! Layouts for ordinary Rust enums stay out of the SDK UDT table. A
//! fieldless enum is its u32 discriminant. A data variant carries the same
//! kind of tag at vector index zero, then payloads in declaration order.
use super::*;
use generic::Payload;
use syn::visit_mut::VisitMut;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::soroban) enum Shape {
    Unit,
    Tuple,
    Record,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::soroban) struct Variant<T = Payload> {
    pub tag: u32,
    pub shape: Shape,
    pub fields: Vec<(String, T)>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::soroban) struct Layout<T = Payload> {
    pub scalar: bool,
    pub cases: BTreeMap<String, Variant<T>>,
    pub default: Option<String>,
}

pub(in crate::soroban) struct Template {
    pub ident: Ident,
    pub generics: syn::Generics,
    pub layout: Layout<syn::Type>,
}

impl Template {
    // Resolve all payload fields in the same type expansion budget. A
    // recursive generic type must never reset the parser depth or budget.
    pub fn resolve(&self, mut parse: impl FnMut(&syn::Type) -> Res<Ty>) -> Res<Layout> {
        let mut cases = BTreeMap::new();
        for (id, case) in &self.layout.cases {
            let fields = case
                .fields
                .iter()
                .map(|(name, t)| {
                    let field = Payload::resolve(t, &self.ident, &self.generics, &mut parse)?;
                    Ok((name.clone(), field))
                })
                .collect::<Res<_>>()?;
            cases.insert(
                id.clone(),
                Variant {
                    tag: case.tag,
                    shape: case.shape,
                    fields,
                },
            );
        }
        Ok(Layout {
            scalar: self.layout.scalar,
            cases,
            default: self.layout.default.clone(),
        })
    }
}

impl Layout {
    // Indirect Self fields have no additional concrete types to check.
    pub fn values(&self) -> impl Iterator<Item = &Ty> {
        self.cases
            .values()
            .flat_map(|v| &v.fields)
            .filter_map(|(_, field)| field.value())
    }

    pub fn pack(&self, ty: &Ty, variant: &Variant, values: Vec<Expr>) -> Expr {
        let ty = ty.clone();
        let tag = Expr::literal(Ty::U32, variant.tag);
        if self.scalar {
            Expr::call(Op::Representation, vec![tag], ty)
        } else {
            let mut args = vec![tag];
            args.extend(values);
            Expr::call(Op::Pack(vec![]), args, ty)
        }
    }
}

pub(super) fn template(s: &syn::ItemEnum) -> Res<Template> {
    let owner = &s.ident;
    if s.variants.is_empty() {
        return Err("use a nonempty local enum".into());
    }
    let scalar = s
        .variants
        .iter()
        .all(|v| matches!(v.fields, syn::Fields::Unit));
    let (_, derive_default) = type_attribute(&s.attrs, scalar)?;
    let mut layout = Layout {
        scalar,
        cases: BTreeMap::new(),
        default: None,
    };
    let mut used = BTreeSet::new();
    let mut next = Some(0);
    let mut normalize = receivers::Owner::declaration(&s.ident, &s.generics);
    for v in &s.variants {
        let case = v.ident.to_string();
        let tag = match &v.discriminant {
            Some((_, expr)) if scalar => unsigned(expr)?,
            Some(_) => return Err("explicit discriminants require a fieldless local enum".into()),
            None => next.ok_or("local enum discriminant overflows u32")?,
        };
        if !used.insert(tag) {
            return Err(format!("duplicate enum value {tag}"));
        }
        next = tag.checked_add(1);
        let shape = match v.fields {
            syn::Fields::Unit => Shape::Unit,
            syn::Fields::Named(_) => Shape::Record,
            syn::Fields::Unnamed(_) => Shape::Tuple,
        };
        let mut fields = vec![];
        let mut seen = BTreeSet::new();
        for (index, field) in v.fields.iter().enumerate() {
            let id = field
                .ident
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| index.to_string());
            if !seen.insert(id.clone()) || !field.attrs.iter().all(is_doc_or_lint) {
                return Err(format!(
                    "duplicate or attributed field {owner}::{case}.{id}"
                ));
            }
            let mut ty = field.ty.clone();
            if matches!(ty, syn::Type::Reference(_)) {
                return Err("store an owned value in a local enum".into());
            }
            normalize.visit_type_mut(&mut ty);
            fields.push((id, ty));
        }
        let variant = Variant { tag, shape, fields };
        for attr in v.attrs.iter().filter(|a| !is_doc_or_lint(a)) {
            if !attr.path().is_ident("default")
                || !matches!(attr.meta, syn::Meta::Path(_))
                || !derive_default
                || shape != Shape::Unit
                || layout.default.is_some()
            {
                return Err("use #[default] on one unit variant with #[derive(Default)]".into());
            }
            layout.default = Some(case.clone());
        }
        if layout.cases.insert(case.clone(), variant).is_some() {
            return Err(format!("duplicate variant {case}"));
        }
    }
    if derive_default && layout.default.is_none() {
        return Err("mark the default unit variant with #[default]".into());
    }
    Ok(Template {
        ident: s.ident.clone(),
        generics: s.generics.clone(),
        layout,
    })
}

// A local enum may contain other private products and sums. Follow
// by-value edges after collecting all declarations, including aliases.
pub(super) fn validate(defs: &Defs) -> Res<()> {
    let mut checked = BTreeSet::new();
    for owner in &defs.names.local_records {
        acyclic(
            &Ty::LocalRecord(owner.clone()),
            defs,
            &mut BTreeSet::new(),
            &mut checked,
        )?;
    }
    for owner in defs.local_enums.keys() {
        acyclic(
            &Ty::LocalEnum(owner.clone()),
            defs,
            &mut BTreeSet::new(),
            &mut checked,
        )?;
    }
    Ok(())
}

fn acyclic(
    ty: &Ty,
    defs: &Defs,
    active: &mut BTreeSet<String>,
    checked: &mut BTreeSet<String>,
) -> Res<()> {
    match ty {
        Ty::LocalEnum(name) | Ty::LocalRecord(name) => {
            if checked.contains(name) {
                return Ok(());
            }
            if active.len() >= 64 || !active.insert(name.clone()) {
                return Err(format!(
                    "recursive or excessively deep local data type {name}"
                ));
            }
            if let Some(layout) = defs.local_enums.get(name) {
                for field in layout.values() {
                    field.valid(defs)?;
                    acyclic(field, defs, active, checked)?;
                }
            } else if let Some(Data::Union(cases)) = defs.types.get(name) {
                // A private product may embed an SDK union whose Rust
                // payloads keep independent Option or Result tags.
                for field in cases.values().flatten() {
                    acyclic(&defs.record_member(ty, field), defs, active, checked)?;
                }
            } else {
                let (fields, _) = defs
                    .record_fields(ty)
                    .ok_or("missing local record layout")?;
                for (_, field) in fields.iter() {
                    acyclic(field, defs, active, checked)?;
                }
            }
            active.remove(name);
            checked.insert(name.clone());
        }
        Ty::GenericEnum(sum) => {
            for field in sum.layout.values() {
                acyclic(field, defs, active, checked)?;
            }
        }
        Ty::GenericRecord(record) => {
            for field in record.values() {
                acyclic(field, defs, active, checked)?;
            }
        }
        Ty::Tuple(parts) => {
            for part in parts {
                acyclic(part, defs, active, checked)?;
            }
        }
        Ty::Array(t, _) | Ty::Option(t) | Ty::LocalOption(t) => acyclic(t, defs, active, checked)?,
        Ty::Result(t, e) | Ty::LocalResult(t, e) => {
            acyclic(t, defs, active, checked)?;
            acyclic(e, defs, active, checked)?;
        }
        _ => {}
    }
    Ok(())
}
