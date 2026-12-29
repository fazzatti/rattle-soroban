//! Generated SDK schemas need the crate in which each type was declared.
//! Cargo's package name and its Rust library name can be different.
use super::*;

pub(super) fn take(attrs: &mut Vec<Attribute>) -> syn::Result<Option<String>> {
    let Some(index) = attrs.iter().position(|a| a.path().is_ident("crate_name")) else {
        return Ok(None);
    };
    let attr = attrs.remove(index);
    let name = match &attr.meta {
        syn::Meta::NameValue(v) => string_value(v),
        _ => None,
    };
    let name = name
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .ok_or_else(|| {
            syn::Error::new(
                attr.span(),
                "crate_name must be a Rust library name containing letters, digits or underscores",
            )
        })?;
    if attrs.iter().any(|a| a.path().is_ident("crate_name")) {
        return Err(syn::Error::new(attr.span(), "duplicate crate_name"));
    }
    Ok(Some(name))
}

// Migration inlines local crates under synthetic roots. An inner
// crate_name on such a root identifies the original defining crate.
pub(super) fn dependency(path: &[String]) -> bool {
    matches!(path, [first] if first.strip_prefix("__rattle_dep")
        .is_some_and(|s|!s.is_empty() && s.bytes().all(|b|b.is_ascii_digit())))
}
