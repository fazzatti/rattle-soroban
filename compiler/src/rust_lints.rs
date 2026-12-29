//! Shared by the library parser and the CLI's Rust project migrator.
//! Lint levels do not select items or contribute SDK options. Only accept
//! their list form here, leaving other attributes to the usual diagnostics.
pub(crate) fn is_level(meta: &syn::Meta) -> bool {
    let syn::Meta::List(list) = meta else {
        return false;
    };
    matches!(list.delimiter, syn::MacroDelimiter::Paren(_))
        && ["allow", "expect", "warn", "deny", "forbid"]
            .into_iter()
            .any(|level| list.path.is_ident(level))
}
