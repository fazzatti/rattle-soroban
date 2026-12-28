//! SDK authorization and deployment types share one wire namespace.
//! Include the declarations reached from actual type and value paths.
use super::*;
use syn::visit::{self, Visit};

struct References<'a>(&'a mut BTreeSet<String>);

impl<'ast> Visit<'ast> for References<'_> {
    fn visit_type_path(&mut self, ty: &'ast syn::TypePath) {
        if let Some(id) = ty.path.get_ident() {
            self.0.insert(id.to_string());
        }
        visit::visit_type_path(self, ty);
    }
}

pub(super) fn include(layout: &mut modules::Layout, items: &mut Vec<Item>) -> syn::Result<()> {
    let needed = layout.auth_types.get_mut();
    // The reserved callback has an implicit Context dependency even in
    // the Rattle dialect, which allows unqualified callback signatures.
    if items
        .iter()
        .any(|i| matches!(i, Item::Function(f) if f.custom_auth))
    {
        needed.insert("Context".to_owned());
    }
    if needed.is_empty() {
        return Ok(());
    }
    let library = syn::parse_str::<syn::File>(include_str!("../stdlib/auth.rt"))?;
    let mut declarations = Vec::new();
    for item in library.items {
        let mut fields = BTreeSet::new();
        References(&mut fields).visit_item(&item);
        if let syn::Item::Struct(s) = item {
            declarations.push((s.ident.to_string(), Item::Struct(s), fields));
        } else if let syn::Item::Enum(e) = item {
            declarations.push((e.ident.to_string(), Item::Enum(e), fields));
        }
    }
    // Follow nested and recursive field types without assuming declaration
    // order. Only names present in this library become external wire types.
    loop {
        let before = needed.len();
        for (name, _, fields) in &declarations {
            if needed.contains(name) {
                needed.extend(fields.iter().cloned());
            }
        }
        if needed.len() == before {
            break;
        }
    }
    let mut selected = Vec::new();
    for (name, item, _) in declarations {
        if !needed.contains(&name) {
            continue;
        }
        if layout.origins.paths.contains_key(&name) {
            return Err(syn::Error::new(
                proc_macro2::Span::call_site(),
                format!("duplicate wire type {name}: the SDK and this contract both define it"),
            ));
        }
        layout.origins.sdk(std::iter::once(name));
        selected.push(item);
    }
    items.splice(..0, selected);
    Ok(())
}
