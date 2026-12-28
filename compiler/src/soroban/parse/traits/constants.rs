//! Trait constants have no SDK entry. Resolve them before ordinary
//! inherent constants so an inherited method's Self::C stays bound to
//! its declaring trait even if the contract also defines C.
use super::*;
use syn::ext::IdentExt;

pub(super) type Overrides = BTreeMap<String, syn::ItemConst>;

pub(super) fn declaration(
    input: ParseStream,
    scope: &mut modules::Scope,
    seen: &mut BTreeSet<String>,
) -> syn::Result<syn::TraitItemConst> {
    let mut item: syn::TraitItemConst = input.parse()?;
    item.ident = item.ident.unraw();
    if !item.attrs.iter().all(is_doc_or_lint)
        || !item.generics.params.is_empty()
        || item.generics.where_clause.is_some()
        || !seen.insert(item.ident.to_string())
    {
        return Err(syn::Error::new(
            item.span(),
            "expected a unique concrete trait constant",
        ));
    }
    scope.visit_trait_item_const_mut(&mut item);
    scope.check()?;
    Ok(item)
}

pub(super) fn implementation(
    input: ParseStream,
    scope: &mut modules::Scope,
    values: &mut Overrides,
) -> syn::Result<()> {
    let mut item: syn::ItemConst = input.parse()?;
    item.ident = item.ident.unraw();
    if !item.attrs.iter().all(is_doc_or_lint)
        || !item.generics.params.is_empty()
        || item.generics.where_clause.is_some()
        || values.contains_key(&item.ident.to_string())
    {
        return Err(syn::Error::new(
            item.span(),
            "expected a unique concrete associated constant",
        ));
    }
    scope.visit_type_mut(&mut item.ty);
    scope.visit_expr_mut(&mut item.expr);
    scope.check()?;
    values.insert(item.ident.to_string(), item);
    Ok(())
}

type Member = (String, String);
type Sources = BTreeMap<String, (Ident, Ident)>;

#[derive(Default)]
pub(super) struct Bindings {
    // (concrete owner, member) -> traits providing that member
    candidates: BTreeMap<Member, Sources>,
    // Item indices are stable during Traits::resolve, which only appends.
    defaults: BTreeMap<usize, String>,
}

impl Bindings {
    pub(super) fn inherited(&mut self, index: usize, name: &Ident) {
        self.defaults.insert(index, name.to_string());
    }

    pub(super) fn bind(
        &mut self,
        def: &Definition,
        owner: &Ident,
        mut overrides: Overrides,
        aliases: &associated::Types,
        projections: &mut associated::Projections,
        items: &mut Vec<Item>,
    ) -> syn::Result<()> {
        let name = &def.id;
        for declared in &def.constants {
            let id = declared.ident.unraw();
            let mut ty = declared.ty.clone();
            projections.visit_type_mut(&mut ty);
            let replacement = overrides.remove(&id.to_string());
            let key = format!("{owner}::{name}");
            if let Some((eq, value)) = &declared.default {
                // Check the declared initializer even when overridden. Its
                // private key can never replace the selected implementation.
                let slot = if replacement.is_some() {
                    format!("{key}::default")
                } else {
                    key.clone()
                };
                let mut item = syn::ItemConst {
                    attrs: vec![],
                    vis: Visibility::Inherited,
                    const_token: declared.const_token,
                    ident: id.clone(),
                    generics: Default::default(),
                    colon_token: declared.colon_token,
                    ty: Box::new(ty.clone()),
                    eq_token: *eq,
                    expr: Box::new(value.clone()),
                    semi_token: declared.semi_token,
                };
                projections.visit_expr_mut(&mut item.expr);
                self.inherited(items.len(), name);
                items.push(Item::Constant(Some(slot), item));
            } else if replacement.is_none() {
                return Err(syn::Error::new(
                    id.span(),
                    format!("implementing the methods of {name} also requires associated constant {name}::{id}"),
                ));
            }
            if let Some(mut supplied) = replacement {
                projections.visit_type_mut(&mut supplied.ty);
                projections.visit_expr_mut(&mut supplied.expr);
                if !associated::same_constant_type(aliases, ty, (*supplied.ty).clone())? {
                    return Err(syn::Error::new(
                        supplied.ty.span(),
                        format!("type does not match associated constant {name}::{id}"),
                    ));
                }
                items.push(Item::Constant(Some(key), supplied));
            }
            self.candidates
                .entry((owner.to_string(), id.to_string()))
                .or_default()
                .insert(name.to_string(), (owner.clone(), name.clone()));
        }
        if let Some((id, c)) = overrides.first_key_value() {
            return Err(syn::Error::new(
                c.ident.span(),
                format!("unknown associated constant {name}::{id}"),
            ));
        }
        Ok(())
    }

    pub(super) fn resolve(self, items: &mut [Item]) -> syn::Result<()> {
        if self.candidates.is_empty() {
            return Ok(());
        }
        let inherent = items
            .iter()
            .filter_map(|item| match item {
                Item::Constant(Some(owner), c) => Some((owner.clone(), c.ident.to_string())),
                Item::Function(f) => Some((f.associated.clone()?, f.sig.ident.to_string())),
                _ => None,
            })
            .collect();
        for (i, item) in items.iter_mut().enumerate() {
            let mut resolver = Resolve {
                index: &self,
                inherent: &inherent,
                owner: None,
                inherited: self.defaults.get(&i),
                error: None,
            };
            match item {
                Item::Function(f) => {
                    resolver.owner = f.associated.as_deref();
                    resolver.visit_block_mut(&mut f.block);
                    for (_, clauses) in &mut f.rules {
                        for clause in clauses {
                            resolver.visit_expr_mut(clause);
                        }
                    }
                }
                Item::Constant(owner, c) => {
                    resolver.owner = owner.as_deref().and_then(|key| key.split("::").next());
                    resolver.visit_expr_mut(&mut c.expr);
                }
                _ => continue,
            }
            if let Some(error) = resolver.error {
                return Err(error);
            }
        }
        Ok(())
    }
}

struct Resolve<'a> {
    index: &'a Bindings,
    inherent: &'a BTreeSet<Member>,
    owner: Option<&'a str>,
    inherited: Option<&'a String>,
    error: Option<syn::Error>,
}

impl VisitMut for Resolve<'_> {
    fn visit_expr_path_mut(&mut self, e: &mut syn::ExprPath) {
        let path = &e.path;
        // The internal lookup key must not become another source syntax,
        // especially for a default that was replaced by an override.
        if path.segments.len() > 2 && e.qself.is_none() {
            let owner = &path.segments[0].ident;
            let name = &path.segments[1].ident;
            let id = &path.segments.last().unwrap().ident;
            let target = if owner == "Self" {
                self.owner.unwrap_or("Self").to_owned()
            } else {
                owner.to_string()
            };
            if self
                .index
                .candidates
                .get(&(target, id.to_string()))
                .is_some_and(|traits| traits.contains_key(&name.to_string()))
            {
                self.error = Some(syn::Error::new(
                    id.span(),
                    format!("use <{owner} as {name}>::{id}"),
                ));
            }
            return;
        }
        if path.leading_colon.is_some()
            || path.segments.len() != 2
            || path.segments.iter().any(|p| !p.arguments.is_none())
        {
            return;
        }
        let first = &path.segments[0].ident;
        let id = &path.segments[1].ident;
        let (base, explicit) = match &e.qself {
            Some(q) if q.as_token.is_some() => {
                let syn::Type::Path(t) = &*q.ty else { return };
                let Some(owner) = t.path.get_ident() else {
                    return;
                };
                (owner, Some(first.to_string()))
            }
            Some(_) => return,
            None => (first, None),
        };
        let mut owner = base.to_string();
        let mut requested = explicit.as_ref();
        if base == "Self" {
            let Some(concrete) = self.owner else { return };
            owner = concrete.to_owned();
            requested = requested.or(self.inherited);
        }
        let key = (owner, id.to_string());
        let Some(traits) = self.index.candidates.get(&key) else {
            return;
        };
        let (owner, name) = match requested {
            Some(name) => {
                let Some(source) = traits.get(name) else {
                    return;
                };
                source
            }
            None if self.inherent.contains(&key) => return,
            None if traits.len() == 1 => traits.first_key_value().unwrap().1,
            None => {
                self.error = Some(syn::Error::new(
                    id.span(),
                    format!("ambiguous associated constant {id}"),
                ));
                return;
            }
        };
        // Already-normalized raw identifiers can be Rust keywords. Never
        // reparse their unescaped spelling as source text.
        let mut qualified = syn::Path::from(owner.clone());
        qualified.segments.push(name.clone().into());
        qualified.segments.push(id.clone().into());
        e.path = qualified;
        e.qself = None;
    }

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        if let Ok(mut args) =
            m.parse_body_with(Punctuated::<syn::Expr, Token![,]>::parse_terminated)
        {
            for arg in &mut args {
                self.visit_expr_mut(arg);
            }
            m.tokens = args.into_token_stream();
        }
    }
}
