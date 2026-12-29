//! SDK event fields can borrow their values. Lifetimes belong to the
//! local event instance and never appear in its spec or host arguments.
use super::*;

// A tuple is a single event parameter in the spec, but each of its
// components can borrow for a different lifetime. Field names cannot
// contain '.', so the same paths work for lifetime bounds and projections.
fn erase(
    ty: &mut syn::Type,
    path: &str,
    borrow: &mut impl FnMut(&str, bool, &syn::TypeReference) -> Res<()>,
) -> Res<()> {
    let mut optional = false;
    let ty = match ty {
        syn::Type::Path(p)
            if p.qself.is_none()
                && p.path.segments.len() == 1
                && p.path.segments[0].ident == "Option" =>
        {
            let syn::PathArguments::AngleBracketed(g) = &mut p.path.segments[0].arguments else {
                return Ok(());
            };
            let Some(syn::GenericArgument::Type(inner)) = g.args.first_mut() else {
                return Ok(());
            };
            optional = true;
            inner
        }
        ty => ty,
    };
    match ty {
        syn::Type::Tuple(t) => {
            for (i, item) in t.elems.iter_mut().enumerate() {
                erase(item, &format!("{path}.{i}"), borrow)?;
            }
        }
        syn::Type::Reference(r) => {
            borrow(path, optional, r)?;
            *ty = (*r.elem).clone();
        }
        _ => {}
    }
    Ok(())
}

// A top-level &Result field can call IntoVal by autoderef. The SDK's
// tuple and Option encoders instead require TryIntoVal for the reference
// itself. Check the resolved type so that aliases follow the same rule.
pub(super) fn validate(owner: &str, ty: &Ty, path: &str, borrows: &EventBorrows) -> Res<()> {
    if borrows.optional.contains(path)
        && !matches!(ty, Ty::Option(t) if !matches!(**t, Ty::Result(..)))
    {
        return Err(format!(
            "event field {owner}.{path} needs an optional reference that converts to Val"
        ));
    }
    if path.contains('.') && borrows.fields.contains(path) && matches!(ty, Ty::Result(..)) {
        return Err(format!(
            "event field {owner}.{path} needs a tuple member that converts to Val"
        ));
    }
    let inner = match ty {
        Ty::Option(t) => t.as_ref(),
        ty => ty,
    };
    if let Ty::Tuple(items) = inner {
        for (i, item) in items.iter().enumerate() {
            validate(owner, item, &format!("{path}.{i}"), borrows)?;
        }
    }
    Ok(())
}

pub(super) fn normalize(s: &mut syn::ItemStruct) -> Res<EventBorrows> {
    let mut declared = BTreeMap::new();
    for p in &s.generics.params {
        let syn::GenericParam::Lifetime(l) = p else {
            return Err("contract events support lifetime parameters only".into());
        };
        let id = l.lifetime.ident.to_string();
        if matches!(id.as_str(), "static" | "_")
            || !l.attrs.is_empty()
            || declared.insert(id, false).is_some()
        {
            return Err("expected distinct, named event lifetimes".into());
        }
    }

    // The guest captures immutable field values. All ordinary references
    // can share the local event's lifetime, even with mutual bounds. Only
    // a path to 'static requires stronger evidence at construction.
    let resolve = |lifetime: &syn::Lifetime| -> Res<String> {
        let id = lifetime.ident.to_string();
        if id != "static" && !declared.contains_key(&id) {
            return Err(format!("undeclared lifetime '{id} in event bound"));
        }
        Ok(id)
    };
    let mut longer = BTreeMap::<String, Vec<String>>::new();
    let mut constrain =
        |source: &syn::Lifetime, bounds: &Punctuated<syn::Lifetime, Token![+]>| -> Res<()> {
            let source = resolve(source)?;
            for bound in bounds {
                longer
                    .entry(resolve(bound)?)
                    .or_default()
                    .push(source.clone());
            }
            Ok(())
        };
    for parameter in s.generics.lifetimes() {
        constrain(&parameter.lifetime, &parameter.bounds)?;
    }
    if let Some(clause) = &s.generics.where_clause {
        for predicate in &clause.predicates {
            let syn::WherePredicate::Lifetime(bound) = predicate else {
                return Err("event where clauses only support lifetime bounds".into());
            };
            constrain(&bound.lifetime, &bound.bounds)?;
        }
    }
    let mut borrowed = BTreeMap::new();
    let mut optional = BTreeSet::new();
    for f in &mut s.fields {
        // The macro consumes both markers. Topic membership is determined
        // solely by #[topic], so a bare #[data] has the default location.
        f.attrs.retain(|a| !a.path().is_ident("data"));
        // Unnamed fields were rejected before normalization.
        let field = f.ident.as_ref().unwrap().to_string();
        erase(&mut f.ty, &field, &mut |path, payload, r| {
            let Some(lifetime) = &r.lifetime else {
                return Err("a borrowed event field needs a named lifetime".into());
            };
            if r.mutability.is_some() {
                return Err("event fields can only borrow immutable values".into());
            }
            let id = lifetime.ident.to_string();
            if id != "static" {
                *declared
                    .get_mut(&id)
                    .ok_or("undeclared lifetime on a borrowed event field")? = true;
            }
            if payload {
                optional.insert(path.to_string());
            }
            borrowed.insert(path.to_string(), id);
            Ok(())
        })?;
    }
    if declared.values().any(|used| !used) {
        return Err("unused lifetime in event declaration".into());
    }
    // A use such as Notice<'_, 'static> may be stricter than the
    // declaration. Keep the transitive field sets in parameter order.
    let fields_for = |name: String| -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut queue = vec![name];
        while let Some(lifetime) = queue.pop() {
            if seen.insert(lifetime.clone()) {
                if let Some(bounds) = longer.get(&lifetime) {
                    queue.extend(bounds.iter().cloned());
                }
            }
        }
        borrowed
            .iter()
            .filter(|(_, lifetime)| seen.contains(*lifetime))
            .map(|(field, _)| field.clone())
            .collect()
    };
    Ok(EventBorrows {
        fields: borrowed
            .keys()
            .filter(|k| !optional.contains(*k))
            .cloned()
            .collect(),
        optional,
        permanent: fields_for("static".into()),
        parameters: s
            .generics
            .lifetimes()
            .map(|p| fields_for(p.lifetime.ident.to_string()))
            .collect(),
    })
}
