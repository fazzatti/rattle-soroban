//! A constant in an inherent impl never creates an entry point. Use
//! the ordinary closed-expression evaluator under an owner-qualified
//! key, so separate contracts can each define a LIMIT.
use super::*;
use syn::ext::IdentExt;

pub(super) fn next(input: ParseStream) -> syn::Result<bool> {
    let look = input.fork();
    look.call(Attribute::parse_outer)?;
    look.parse::<Visibility>()?;
    Ok(look.peek(Token![const]) && look.peek2(Ident))
}

pub(super) fn parse(
    input: ParseStream,
    id: &Ident,
    scope: &mut modules::Scope,
) -> syn::Result<Item> {
    let mut c: syn::ItemConst = input.parse()?;
    if !attribute(&c.attrs)?.is_empty()
        || !c.generics.params.is_empty()
        || c.generics.where_clause.is_some()
    {
        return Err(syn::Error::new(
            c.span(),
            "expected a concrete associated constant",
        ));
    }
    c.ident = c.ident.unraw();
    scope.visit_type_mut(&mut c.ty);
    scope.visit_expr_mut(&mut c.expr);
    scope.check()?;
    receivers::Owner::declaration(id, &Default::default()).visit_expr_mut(&mut c.expr);
    Ok(Item::Constant(Some(id.to_string()), c))
}

pub(in crate::soroban::parse) fn resolve(items: &mut [Item]) -> syn::Result<()> {
    let mut owners = BTreeMap::<String, BTreeSet<String>>::new();
    for item in items.iter() {
        if let Item::Constant(Some(owner), c) = item {
            owners
                .entry(owner.clone())
                .or_default()
                .insert(c.ident.to_string());
        }
    }
    for item in items {
        let Item::Function(body) = item else { continue };
        let Some(id) = &body.associated else { continue };
        let Some(members) = owners.get(id) else {
            continue;
        };
        let method = &body.sig.ident;
        if members.contains(&method.to_string()) {
            return Err(syn::Error::new(
                method.span(),
                format!("duplicate associated item {id}::{method}"),
            ));
        }
        // Resolve after trait defaults have been assigned an owner and
        // their associated types have been substituted.
        let mut owner =
            receivers::Owner::declaration(&Ident::new(id, method.span()), &Default::default());
        owner.visit_block_mut(&mut body.block);
        for (_, clauses) in &mut body.rules {
            for expr in clauses {
                owner.visit_expr_mut(expr);
            }
        }
    }
    Ok(())
}
