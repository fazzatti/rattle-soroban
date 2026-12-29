//! Select active Rust syntax before walking files or resolving imports.
//! The span of a disabled node subsumes all of its nested attributes.
//! Keep comments, names and formatting outside the selected edits.
use super::{
    super::cfg::{Context, Predicate},
    BuildResult,
};
use std::{cmp::Reverse, collections::BTreeMap};
use syn::{
    parse::ParseStream,
    punctuated::Punctuated,
    spanned::Spanned,
    visit::{self, Visit},
    AttrStyle, Attribute, Meta, Token,
};

type Region = Option<(usize, Reverse<usize>)>;

#[derive(Default)]
struct Sites<'a> {
    owners: Vec<&'a dyn Spanned>,
    attrs: BTreeMap<Region, Vec<&'a Attribute>>,
    queries: Vec<&'a syn::Macro>,
}

impl Sites<'_> {
    // Computing a syn span tokenizes its subtree. Only do this for nodes
    // with a conditional attribute. When a statement and its expression
    // share their first token, consume the statement's semicolon as well.
    fn region(&self) -> Region {
        let (site, parents) = self.owners.split_last()?;
        let mut span = site.span().byte_range();
        for parent in parents.iter().rev() {
            let outer = parent.span().byte_range();
            if outer.start != span.start {
                break;
            }
            span = outer;
        }
        Some((span.start, Reverse(span.end)))
    }
}

macro_rules! owner {
    ($method:ident,$node:ty) => {
        fn $method(&mut self, v: &'ast $node) {
            self.owners.push(v);
            visit::$method(self, v);
            self.owners.pop();
        }
    };
}

impl<'ast> Visit<'ast> for Sites<'ast> {
    owner!(visit_item, syn::Item);
    owner!(visit_impl_item, syn::ImplItem);
    owner!(visit_trait_item, syn::TraitItem);
    owner!(visit_foreign_item, syn::ForeignItem);
    owner!(visit_variant, syn::Variant);
    owner!(visit_field, syn::Field);
    owner!(visit_field_value, syn::FieldValue);
    owner!(visit_field_pat, syn::FieldPat);
    owner!(visit_generic_param, syn::GenericParam);
    owner!(visit_fn_arg, syn::FnArg);
    owner!(visit_arm, syn::Arm);
    owner!(visit_stmt, syn::Stmt);
    owner!(visit_expr, syn::Expr);

    fn visit_attribute(&mut self, a: &'ast Attribute) {
        if a.path().is_ident("cfg")
            || a.path().is_ident("cfg_attr")
            || a.path().is_ident("test")
            || crate::rust_lints::is_level(&a.meta)
        {
            let region = self.region();
            self.attrs.entry(region).or_default().push(a);
        }
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if mac.path.is_ident("cfg") {
            self.queries.push(mac);
        }
    }
}

fn attr(
    meta: &Meta,
    inner: bool,
    src: &str,
    cfg: &Context,
    depth: usize,
) -> BuildResult<Option<String>> {
    if depth >= 32 {
        return Err("cfg_attr nesting exceeds 32 levels.".into());
    }
    let mut body = String::new();
    if meta.path().is_ident("test") {
        return Ok(None);
    }
    if meta.path().is_ident("cfg") {
        if !meta
            .require_list()?
            .parse_args::<Predicate>()?
            .evaluate(cfg)?
        {
            return Ok(None);
        }
    } else if meta.path().is_ident("cfg_attr") {
        let parse = |input: ParseStream| {
            let condition = Predicate::read(input, 0)?;
            input.parse::<Token![,]>()?;
            let attrs = Punctuated::<Meta, Token![,]>::parse_terminated(input)?;
            Ok((condition, attrs))
        };
        let (condition, attrs) = meta.require_list()?.parse_args_with(parse)?;
        if condition.evaluate(cfg)? {
            for a in attrs {
                let Some(text) = attr(&a, inner, src, cfg, depth + 1)? else {
                    return Ok(None);
                };
                body.push_str(&text);
            }
        }
    } else if !crate::rust_lints::is_level(meta) {
        // Only emitted attributes belong in the lowered source. Filter lint
        // levels here as well as at top level so cfg_attr cannot restore one.
        let marker = if inner { "#!" } else { "#" };
        body = format!("{marker}[{}]", &src[meta.span().byte_range()]);
    }
    Ok(Some(body))
}

// Removing a field, argument or variant must consume its separator.
fn separator(src: &str, end: usize) -> usize {
    use rustc_lexer::TokenKind::*;
    let mut offset = end;
    for token in rustc_lexer::tokenize(&src[end..]) {
        offset += token.len;
        match token.kind {
            LineComment | BlockComment { .. } | Whitespace => continue,
            Comma => return offset,
            _ => break,
        }
    }
    end
}

pub(super) fn filter(src: &str, file: &syn::File, cfg: &Context) -> BuildResult<Option<String>> {
    let mut sites = Sites::default();
    sites.visit_file(file);
    let mut edits = vec![];
    let mut removed = vec![];
    let mut until = 0;
    for (region, attrs) in sites.attrs {
        if region.is_some_and(|(start, _)| start < until) {
            continue;
        }
        let base = edits.len();
        let mut error = None;
        for a in attrs {
            match attr(&a.meta, matches!(a.style, AttrStyle::Inner(_)), src, cfg, 0) {
                Ok(Some(text)) => edits.push((a.span().byte_range(), text)),
                Ok(None) => {
                    let Some((start, Reverse(end))) = region else {
                        return Ok(None);
                    };
                    edits.truncate(base);
                    until = separator(src, end);
                    removed.push(start..until);
                    edits.push((start..until, String::new()));
                    error = None;
                    break;
                }
                Err(e) => error = Some(e),
            }
        }
        if let Some(e) = error {
            return Err(e);
        }
    }
    for mac in sites.queries {
        let range = mac.span().byte_range();
        let i = removed.partition_point(|prior| prior.end <= range.start);
        if removed
            .get(i)
            .is_some_and(|prior| prior.contains(&range.start))
        {
            continue;
        }
        let value = mac.parse_body::<Predicate>()?.evaluate(cfg)?;
        edits.push((range, value.to_string()));
    }
    let mut text = src.to_owned();
    edits.sort_by_key(|(range, _)| range.start);
    for (range, replacement) in edits.into_iter().rev() {
        text.replace_range(range, &replacement);
    }
    Ok(Some(text))
}
