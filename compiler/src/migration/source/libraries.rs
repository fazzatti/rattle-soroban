//! Link local path dependencies without running Cargo. Rewrite just the
//! roots of Rust paths. In particular "crate" inside a library names that
//! library. Preserve all other source text for the migration review.
use super::{super::manifest::PackageSource, modules, BuildResult, Path, Range};
use std::collections::BTreeMap;
use syn::{
    visit::{self, Visit},
    Ident, UseTree,
};

pub(super) fn link(package: &PackageSource, root: &Path) -> BuildResult<String> {
    let mut input = read(package, root, None)?;
    let mut dependencies = Vec::new();
    let mut getters = input.contains("spec_xdr");
    for (id, source) in &package.libraries {
        let text = read(source, root, Some(id))?;
        getters |= text.contains("spec_xdr");
        dependencies.push((id, source, text));
    }
    if getters {
        provenance(package, &mut input)?;
    }
    for (id, source, mut text) in dependencies {
        if getters {
            provenance(source, &mut text)?;
        }
        input.push_str(&format!("\nmod {id} {{\n{text}\n}}\n"));
    }
    Ok(input)
}

// Getter bytes use the defining Rust library's name, even through a
// renamed dependency. Retain an explicit marker and leave contracts
// with only standard SDK declarations unchanged. Modules and macros
// can supply user types even when there are none at the top level.
fn provenance(pkg: &PackageSource, text: &mut String) -> BuildResult<()> {
    let Some(name) = &pkg.crate_name else {
        return Ok(());
    };
    let file = syn::parse_file(text)?;
    let supplied = file.attrs.iter().any(|a| a.path().is_ident("crate_name"));
    let defines_types = file.items.iter().any(|item| match item {
        syn::Item::Struct(s) => !s.attrs.iter().any(|a| a.path().is_ident("contract")),
        syn::Item::Enum(_) | syn::Item::Macro(_) | syn::Item::Mod(_) => true,
        _ => false,
    });
    if !supplied && defines_types {
        text.insert_str(0, &format!("#![crate_name = {name:?}]\n"));
    }
    Ok(())
}

fn read(pkg: &PackageSource, root: &Path, name: Option<&str>) -> BuildResult<String> {
    let src = modules::load(&pkg.path, &pkg.cfg)?;
    let (mut text, _) = rattle_soroban::embed_contract_files(src, root, &pkg.directory)?;
    if name.is_some() || !pkg.aliases.is_empty() {
        let mut link = Rewrite {
            name,
            aliases: &pkg.aliases,
            edits: vec![],
        };
        link.visit_file(&syn::parse_file(&text)?);
        link.edits.sort_by_key(|e| e.0.start);
        for (range, to) in link.edits.into_iter().rev() {
            text.replace_range(range, &to);
        }
    }
    Ok(text)
}

struct Rewrite<'a> {
    name: Option<&'a str>,
    aliases: &'a BTreeMap<String, String>,
    edits: Vec<(Range<usize>, String)>,
}

impl Rewrite<'_> {
    fn replace(&mut self, ident: &Ident, start: Option<usize>, import: bool) {
        let id = ident.to_string();
        let resolved = if id == "crate" {
            self.name
        } else {
            self.aliases.get(&id).map(String::as_str)
        };
        if let Some(module) = resolved {
            let mut range = ident.span().byte_range();
            if let Some(at) = start {
                range.start = at;
            }
            let mut to = format!("crate::{module}");
            if import {
                to.push_str(&format!(" as {id}"));
            }
            self.edits.push((range, to));
        }
    }
    fn imports(&mut self, tree: &UseTree, start: Option<usize>) {
        match tree {
            UseTree::Group(group) => {
                for item in &group.items {
                    self.imports(item, None);
                }
            }
            UseTree::Path(p) => self.replace(&p.ident, start, false),
            UseTree::Rename(r) => self.replace(&r.ident, start, false),
            UseTree::Name(n) => self.replace(&n.ident, start, true),
            UseTree::Glob(_) => {}
        }
    }
}

impl<'ast> Visit<'ast> for Rewrite<'_> {
    fn visit_path(&mut self, p: &'ast syn::Path) {
        if p.segments.len() > 1 {
            self.replace(
                &p.segments[0].ident,
                p.leading_colon.map(|t| t.spans[0].byte_range().start),
                false,
            );
        }
        visit::visit_path(self, p);
    }
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.imports(
            &item.tree,
            item.leading_colon.map(|t| t.spans[0].byte_range().start),
        );
    }
}
