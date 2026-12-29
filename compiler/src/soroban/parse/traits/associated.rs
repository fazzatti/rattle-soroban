//! Resolve a projection within the particular local implementation that
//! supplies it. Keep principal types on the source side of monomorphization:
//! an associated item can itself contain tuples or owner parameters.
use super::*;
use syn::{visit_mut, Type};

pub(super) type Types = BTreeMap<String, Type>;

// Follow concrete aliases transitively, including within tuples and
// generic arguments. Keep a total substitution budget as an acyclic
// alias can duplicate its children, and reject cycles before recursing.
struct Expand<'a> {
    types: &'a Types,
    projected: bool,
    stack: Vec<String>,
    remaining: usize,
    error: Option<syn::Error>,
}

impl<'a> Expand<'a> {
    fn new(types: &'a Types, projected: bool) -> Self {
        Self {
            types,
            projected,
            stack: vec![],
            remaining: 1024,
            error: None,
        }
    }

    fn key(&self, ty: &Type) -> Option<String> {
        let Type::Path(p) = ty else { return None };
        if p.qself.is_some() {
            return None;
        }
        if self.projected {
            let parts = &p.path.segments;
            (parts.len() == 2 && parts[0].ident == "Self" && parts[1].arguments.is_none())
                .then(|| parts[1].ident.to_string())
        } else {
            p.path.get_ident().map(ToString::to_string)
        }
    }

    fn finish(self) -> syn::Result<()> {
        self.error.map_or(Ok(()), Err)
    }
}

impl VisitMut for Expand<'_> {
    fn visit_type_mut(&mut self, ty: &mut Type) {
        if self.error.is_some() {
            return;
        }
        if self.projected && matches!(ty, Type::Path(p) if p.qself.is_some()) {
            self.error = Some(syn::Error::new(
                ty.span(),
                "qualified type paths are not supported in an SDK impl signature",
            ));
            return;
        }
        if let Some(id) = self.key(ty) {
            if let Some(t) = self.types.get(&id) {
                if self.remaining == 0 || self.stack.len() >= 128 || self.stack.contains(&id) {
                    self.error = Some(syn::Error::new(
                        ty.span(),
                        "recursive or excessively large type alias in trait signature",
                    ));
                    return;
                }
                self.remaining -= 1;
                self.stack.push(id);
                *ty = t.clone();
                self.visit_type_mut(ty);
                self.stack.pop();
                return;
            }
        }
        visit_mut::visit_type_mut(self, ty);
    }
}

// SDK 30.1 flattens Self::Reply before deciding if the generated client
// unpacks Result. An ordinary alias for Result deliberately remains opaque.
pub(super) fn sdk_types(types: &mut Types, methods: &mut [Body]) -> syn::Result<()> {
    let original = types.clone();
    let mut expand = Expand::new(&original, true);
    for ty in types.values_mut() {
        expand.visit_type_mut(ty);
    }
    for method in methods {
        let output =
            matches!(&method.sig.output,syn::ReturnType::Type(_,ty) if expand.key(ty).is_some());
        expand.visit_signature_mut(&mut method.sig);
        if output {
            method.client_result = services::result(&method.sig);
        }
    }
    expand.finish()
}

// Expand concrete aliases only for comparing contract method signatures.
// Comparing wire types here would erase distinctions like &T and T, or
// usize and u32. Keep the original signatures for SDK code generation.
pub(super) fn through_aliases(
    aliases: &Types,
    declaration: &syn::Signature,
    implementation: &syn::Signature,
) -> syn::Result<bool> {
    let mut canonical = Expand::new(aliases, false);
    let mut declaration = declaration.clone();
    let mut implementation = implementation.clone();
    canonical.visit_signature_mut(&mut declaration);
    canonical.visit_signature_mut(&mut implementation);
    canonical.finish()?;
    Ok(matches_signature(&declaration, &implementation))
}

pub(super) fn same_constant_type(
    aliases: &Types,
    mut expected: Type,
    mut actual: Type,
) -> syn::Result<bool> {
    let mut canonical = Expand::new(aliases, false);
    canonical.visit_type_mut(&mut expected);
    canonical.visit_type_mut(&mut actual);
    canonical.finish()?;
    Ok(expected.to_token_stream().to_string() == actual.to_token_stream().to_string())
}

pub(super) fn declaration(
    block: ParseStream,
    sdk: bool,
    types: &mut BTreeSet<String>,
) -> syn::Result<()> {
    let item: syn::TraitItemType = block.parse()?;
    if sdk
        || !attribute(&item.attrs)?.is_empty()
        || !item.generics.params.is_empty()
        || item.generics.where_clause.is_some()
        || !item.bounds.is_empty()
        || item.default.is_some()
        || !types.insert(item.ident.to_string())
    {
        return Err(syn::Error::new(
            item.ident.span(),
            "use a unique type Item; in a private local trait",
        ));
    }
    Ok(())
}

pub(super) fn implementation(
    block: ParseStream,
    scope: &mut modules::Scope,
    owner: &Target,
    sdk: bool,
    types: &mut Types,
) -> syn::Result<()> {
    let mut item: syn::ImplItemType = block.parse()?;
    if !attribute(&item.attrs)?.is_empty()
        || !matches!(item.vis, Visibility::Inherited)
        || item.defaultness.is_some()
        || !item.generics.params.is_empty()
        || item.generics.where_clause.is_some()
        || types.contains_key(&item.ident.to_string())
    {
        return Err(syn::Error::new(
            item.ident.span(),
            "use one type Item = T; for each declared associated type",
        ));
    }
    scope.associated_type(&owner.generics, &mut item.ty)?;
    if !sdk {
        receivers::Owner::declaration(&owner.ident, &owner.generics).visit_type_mut(&mut item.ty);
    }
    types.insert(item.ident.to_string(), item.ty);
    Ok(())
}

// The same associated name can appear in several bounds. An unqualified
// use is resolved only when exactly one of those traits supplies the item.
#[derive(Default)]
pub(in crate::soroban) struct Projections {
    values: BTreeMap<String, BTreeMap<String, Types>>,
}

impl Projections {
    pub(super) fn for_owner(
        id: &Ident,
        permitted: bool,
        expected: &BTreeSet<String>,
        types: Types,
    ) -> syn::Result<Self> {
        let error = |text| syn::Error::new(id.span(), text);
        if !permitted && (!types.is_empty() || !expected.is_empty()) {
            return Err(error(
                "associated types require a private local implementation or #[contractimpl]"
                    .to_owned(),
            ));
        }
        for name in expected {
            if !types.contains_key(name) {
                return Err(error(format!("missing associated type {id}::{name}")));
            }
        }
        if let Some(name) = types.keys().find(|k| !expected.contains(*k)) {
            return Err(error(format!("unknown associated type {id}::{name}")));
        }
        let mut projections = Self::default();
        projections.insert("Self", &id.to_string(), types);
        Ok(projections)
    }

    pub fn insert(&mut self, owner: &str, id: &str, types: BTreeMap<String, Type>) {
        if !types.is_empty() {
            self.values
                .entry(owner.to_owned())
                .or_default()
                .insert(id.to_owned(), types);
        }
    }

    pub fn body(&mut self, body: &mut Body) {
        if self.values.is_empty() {
            return;
        }
        self.visit_signature_mut(&mut body.sig);
        self.visit_block_mut(&mut body.block);
        for (_, clauses) in &mut body.rules {
            for expr in clauses {
                self.visit_expr_mut(expr);
            }
        }
    }

    fn lookup(&self, qself: Option<&syn::QSelf>, path: &syn::Path) -> Option<&Type> {
        let segments = &path.segments;
        if path.leading_colon.is_some()
            || segments.len() < 2
            || !segments[0].arguments.is_none()
            || !segments[1].arguments.is_none()
        {
            return None;
        }
        let head = segments[0].ident.to_string();
        let member = segments[1].ident.to_string();
        if let Some(qualified) = qself {
            if qualified.as_token.is_none() || qualified.position == 0 {
                return None;
            }
            let Type::Path(p) = qualified.ty.as_ref() else {
                return None;
            };
            let owner = p.path.get_ident()?.to_string();
            return self.values.get(&owner)?.get(&head)?.get(&member);
        }
        let mut candidates = self
            .values
            .get(&head)?
            .values()
            .filter_map(|types| types.get(&member));
        let ty = candidates.next()?;
        candidates.next().is_none().then_some(ty)
    }
}

impl Projections {
    pub fn project_type(&self, ty: &mut Type) -> bool {
        if let Type::Path(p) = ty {
            if p.path.segments.len() == 2 {
                if let Some(projected) = self.lookup(p.qself.as_ref(), &p.path) {
                    *ty = projected.clone();
                    return true;
                }
            }
        }
        false
    }

    pub fn project_expr(&self, e: &mut syn::ExprPath) -> bool {
        if e.path.segments.len() > 2 {
            if let Some(Type::Path(projected)) = self.lookup(e.qself.as_ref(), &e.path) {
                let mut path = projected.path.clone();
                path.segments
                    .extend(e.path.segments.iter().skip(2).cloned());
                e.path = path;
                e.qself = projected.qself.clone();
                return true;
            }
        }
        false
    }
}

impl VisitMut for Projections {
    fn visit_type_mut(&mut self, ty: &mut Type) {
        if !self.project_type(ty) {
            visit_mut::visit_type_mut(self, ty);
        }
    }

    fn visit_expr_path_mut(&mut self, e: &mut syn::ExprPath) {
        self.project_expr(e);
        visit_mut::visit_expr_path_mut(self, e);
    }
}
