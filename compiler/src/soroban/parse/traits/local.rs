//! A declaration may supply defaults to several local records. Resolve
//! Self in each signature with exactly that instance's owner before
//! comparing the full input and output types, including borrow modes.
use super::*;

pub(super) fn records(items: &[Item]) -> BTreeSet<String> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(s)
                if !s.attrs.iter().any(|a| {
                    a.path().is_ident("contract") || a.path().is_ident("contractevent")
                }) =>
            {
                Some(s.ident.to_string())
            }
            Item::Enum(e) => Some(e.ident.to_string()),
            _ => None,
        })
        .collect()
}

pub(super) fn compatible(
    declaration: &syn::Signature,
    implementation: &syn::Signature,
    target: &Target,
) -> syn::Result<bool> {
    let mut segment = syn::PathSegment::from(target.ident.clone());
    if let Some(mut args) = target.owner_args.clone() {
        args.colon2_token = None;
        segment.arguments = syn::PathArguments::AngleBracketed(*args);
    }
    let mut owner = receivers::Owner(segment);
    let mut normalize = |sig: &syn::Signature| {
        let mut sig = sig.clone();
        let mode =
            receivers::receiver(&mut sig).map_err(|e| syn::Error::new(sig.ident.span(), e))?;
        owner.visit_signature_mut(&mut sig);
        Ok::<_, syn::Error>((mode, sig))
    };
    let (expected, declaration) = normalize(declaration)?;
    let (actual, implementation) = normalize(implementation)?;
    Ok(expected == actual && matches_signature(&declaration, &implementation))
}
