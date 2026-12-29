//! One executed example per public named SDK item outside the inherent
//! method inventory. An item witness is deliberately weaker than testing
//! every trait implementation, macro argument or possible Rust program.
mod trait_methods;
mod types;
use super::{annotations, artifacts, sdk};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use syn::{
    ext::IdentExt,
    visit::{self, Visit},
    ImplItem, Item,
};

const WITNESSES: &str = include_str!("../../surface.tsv");

const LEGACY: &str = include_str!("../../legacy-surface.tsv");

// Rustdoc indexes module constants in all.html. Inherent constants have
// anchors on their owner's page, above the separate trait implementations.
fn associated(html: &str) -> impl Iterator<Item = (&str, bool)> {
    let section = html
        .split_once(r#"<h2 id="implementations""#)
        .map_or("", |(_, body)| body.split("<h2 id=").next().unwrap());
    section
        .split(r#"<section id="associatedconstant."#)
        .skip(1)
        .map(|decl| {
            let (name, rest) = decl.split_once(r#"" class=""#).unwrap();
            let (classes, rest) = rest.split_once(r#"">"#).unwrap();
            let detail = rest.split("<section id=").next().unwrap();
            let deprecated = classes.split_ascii_whitespace().any(|s| s == "deprecated")
                || detail.contains(r#"class="stab deprecated""#);
            (name, deprecated)
        })
}

fn inventory(root: &Path) -> (BTreeMap<String, bool>, BTreeMap<String, types::Shape>) {
    let index = fs::read_to_string(root.join("all.html")).unwrap();
    let mut names = BTreeMap::new();
    for tail in index.split("href=\"").skip(1) {
        let href = tail.split('"').next().unwrap();
        let leaf = href.rsplit('/').next().unwrap();
        let kind = leaf.split('.').next().unwrap();
        if matches!(kind, "trait" | "macro" | "attr" | "fn" | "constant") {
            let html = fs::read_to_string(root.join(href)).unwrap();
            let old = html.contains(r#"class="stab deprecated""#);
            assert!(names.insert(href.to_owned(), old).is_none(), "{href}");
        }
    }
    // Read each type page once for both its declaration and its constants.
    let declarations = types::inventory(&index, |href| {
        let html = fs::read_to_string(root.join(href)).unwrap();
        for (name, old) in associated(&html) {
            let key = format!("{href}#associatedconstant.{name}");
            assert!(names.insert(key, old).is_none(), "{href}::{name}");
        }
        html
    });
    (names, declarations)
}

// Derive these spellings independently of the witness column. Two
// re-exports of the same value must each exercise their own namespace.
fn constant_site(item: &str) -> Option<String> {
    if let Some((page, name)) = item.split_once("#associatedconstant.") {
        let ty = page.rsplit('/').next()?.split('.').nth(1)?;
        return Some(format!("path:{ty}::{name}"));
    }
    let (module, page) = item.rsplit_once('/')?;
    let name = page.strip_prefix("constant.")?.strip_suffix(".html")?;
    match (module, name) {
        ("xdr/const", _) => Some(format!("path:xdr::r#const::{name}")),
        ("xdr", "VERSION" | "XDR_FILES_SHA256") => Some(format!("path:{name}")),
        ("xdr", _) => Some(format!("path:xdr::{name}")),
        _ => None,
    }
}

#[derive(Default, Clone)]
struct Sites {
    seen: BTreeSet<String>,
    calls: BTreeSet<String>,
}

impl<'a> Visit<'a> for Sites {
    fn visit_path(&mut self, path: &'a syn::Path) {
        let name = path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect::<Vec<_>>()
            .join("::");
        self.seen.insert(format!("path:{name}"));
        visit::visit_path(self, path);
    }

    fn visit_trait_bound(&mut self, b: &'a syn::TraitBound) {
        self.seen
            .insert(format!("bound:{}", b.path.segments.last().unwrap().ident));
        visit::visit_trait_bound(self, b);
    }

    fn visit_expr_call(&mut self, c: &'a syn::ExprCall) {
        if let syn::Expr::Path(p) = &*c.func {
            if let Some(last) = p.path.segments.last() {
                self.calls.insert(last.ident.to_string());
            }
        }
        visit::visit_expr_call(self, c);
    }

    fn visit_expr_method_call(&mut self, c: &'a syn::ExprMethodCall) {
        self.seen.insert(format!("method:{}", c.method));
        visit::visit_expr_method_call(self, c);
    }

    fn visit_macro(&mut self, m: &'a syn::Macro) {
        self.seen
            .insert(format!("macro:{}", m.path.segments.last().unwrap().ident));
    }

    fn visit_attribute(&mut self, a: &'a syn::Attribute) {
        self.seen
            .insert(format!("attr:{}", a.path().segments.last().unwrap().ident));
    }
}

#[derive(Default)]
struct Module {
    declarations: Sites,
    functions: BTreeMap<String, Sites>,
    aliases: BTreeMap<String, String>,
}

impl<'a> Visit<'a> for Module {
    fn visit_use_rename(&mut self, r: &'a syn::UseRename) {
        self.aliases
            .insert(r.rename.to_string(), r.ident.to_string());
    }

    fn visit_attribute(&mut self, attr: &'a syn::Attribute) {
        self.declarations.visit_attribute(attr);
    }

    fn visit_item_const(&mut self, i: &'a syn::ItemConst) {
        self.declarations.visit_expr(&i.expr);
    }

    fn visit_item_macro(&mut self, i: &'a syn::ItemMacro) {
        self.declarations.visit_macro(&i.mac);
    }

    fn visit_item_fn(&mut self, i: &'a syn::ItemFn) {
        let mut sites = Sites::default();
        sites.visit_item_fn(i);
        self.functions
            .insert(i.sig.ident.unraw().to_string(), sites);
    }

    fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
        for a in &i.attrs {
            self.visit_attribute(a);
        }
        for item in &i.items {
            if let ImplItem::Fn(f) = item {
                let mut sites = Sites::default();
                if let Some((_, tr, _)) = &i.trait_ {
                    sites
                        .seen
                        .insert(format!("impl:{}", tr.segments.last().unwrap().ident));
                }
                sites.visit_impl_item_fn(f);
                self.functions
                    .insert(f.sig.ident.unraw().to_string(), sites);
            }
        }
    }
}

impl Module {
    fn read(pair: &str, rust: bool) -> Self {
        let path = match (pair, rust) {
            ("credits", true) => "guest/credits/src/lib.rs".to_owned(),
            ("credits", false) => "../../../examples/credits/credits.rt".to_owned(),
            (_, true) => format!("../parity/{pair}/lib.rs"),
            (_, false) => format!("../parity/{pair}/contract.rt"),
        };
        let text = fs::read_to_string(path).unwrap();
        let source = if rust { text } else { annotations::strip(text) };
        Self::parse(&source)
    }

    fn parse(source: &str) -> Self {
        let mut module = Self::default();
        module.visit_file(&syn::parse_file(source).unwrap());
        module
    }

    fn sites(&self, entry: &str) -> BTreeSet<String> {
        assert!(self.functions.contains_key(entry), "no entry {entry}");
        let mut result = self.declarations.seen.clone();
        let mut seen = BTreeSet::new();
        let mut next = vec![entry.to_owned()];
        while let Some(name) = next.pop() {
            if let Some(body) = self.functions.get(&name) {
                if seen.insert(name) {
                    result.extend(body.seen.iter().cloned());
                    next.extend(body.calls.iter().cloned());
                }
            }
        }
        for (alias, original) in &self.aliases {
            if result.contains(&format!("path:{alias}")) {
                result.insert(format!("path:{original}"));
            }
        }
        result
    }
}

fn signatures(source: &str) -> BTreeMap<String, String> {
    syn::parse_file(source)
        .unwrap()
        .items
        .into_iter()
        .filter_map(|item| {
            let Item::Trait(mut t) = item else {
                return None;
            };
            let name = t.ident.to_string();
            t.attrs.clear();
            for m in &mut t.items {
                if let syn::TraitItem::Fn(f) = m {
                    f.attrs.clear();
                }
            }
            let file = syn::File {
                shebang: None,
                attrs: vec![],
                items: vec![Item::Trait(t)],
            };
            Some((name, prettyplease::unparse(&file)))
        })
        .collect()
}

#[test]
fn token_interfaces_match_the_pinned_source() {
    let src = fs::read_to_string(sdk().join("token.rs")).unwrap();
    let actual = signatures(include_str!("../../../../src/soroban/stdlib/token.rt"));
    assert_eq!(actual.len(), 2);
    assert_eq!(actual, signatures(&src));
}

#[test]
fn named_sdk_items_have_examples() {
    let methods = super::sdk_rows()
        .map(|line| line.split_once('\t').unwrap())
        .collect();
    check(None, &methods);
}

#[test]
fn an_inherent_constant_is_distinct_from_a_trait_or_reexport() {
    let html = r#"<h2 id="implementations">
        <section id="associatedconstant.BITS" class="associatedconstant"></section>
        <section id="associatedconstant.OLD" class="associatedconstant deprecated"></section>
        <h2 id="trait-implementations">
        <section id="associatedconstant.OTHER" class="associatedconstant"></section>"#;
    assert_eq!(
        associated(html).collect::<Vec<_>>(),
        [("BITS", false), ("OLD", true)]
    );
    assert_eq!(
        constant_site("struct.U256.html#associatedconstant.BITS").as_deref(),
        Some("path:U256::BITS")
    );
    assert_ne!(
        constant_site("xdr/constant.MAX_SIGNERS.html"),
        constant_site("xdr/const/constant.MAX_SIGNERS.html")
    );
}

pub(super) fn check(report: Option<&Path>, methods: &BTreeMap<&str, &str>) {
    let mut modules = BTreeMap::new();
    let mut migrated = BTreeMap::new();
    let migration = artifacts().join("source");
    let mut names = BTreeMap::new();
    for (row, deprecated) in WITNESSES
        .lines()
        .map(|r| (r, false))
        .chain(LEGACY.lines().map(|r| (r, true)))
    {
        let mut cols = row.split('\t');
        let (item, example, site) = (
            cols.next().unwrap(),
            cols.next().unwrap(),
            cols.next().unwrap(),
        );
        assert!(
            cols.next().is_none() && names.insert(item.to_string(), deprecated).is_none(),
            "bad row {row}"
        );
        let (pair, entry) = example.split_once('.').unwrap();
        let exact = constant_site(item);
        if let Some(expected) = &exact {
            assert_eq!(expected, site, "incorrect path for {item}");
            if report.is_some() && migration.is_dir() {
                let module = migrated.entry(pair).or_insert_with(|| {
                    let src = migration.join(format!("reference-{pair}.rt"));
                    Module::parse(&annotations::strip(fs::read_to_string(src).unwrap()))
                });
                assert!(
                    module.functions[entry].seen.contains(site),
                    "missing {site} in migrated {example}"
                );
            }
        }
        for rust in [true, false] {
            let module = modules
                .entry((pair, rust))
                .or_insert_with(|| Module::read(pair, rust));
            let seen = if exact.is_some() {
                module.functions[entry].seen.contains(site)
            } else {
                module.sites(entry).contains(site)
            };
            assert!(seen, "missing {site} for {item} in {example} (Rust={rust})");
        }
        if let Some(dir) = report {
            assert!(
                dir.join(example).is_file(),
                "no successful paired call to {example} for {item}"
            );
        }
    }
    let current = names.values().filter(|&&old| !old).count();
    let associated = names
        .iter()
        .filter(|(item, old)| !**old && item.contains("#associatedconstant."))
        .count();
    assert_eq!(associated, 12);
    assert_eq!(current - associated, 97);
    assert_eq!(names.values().filter(|&&old| old).count(), 1);
    if let Some(dir) = std::env::var_os("RATTLE_PARITY_DOCS").map(PathBuf::from) {
        let (items, declarations) = inventory(&dir);
        assert_eq!(names, items, "review SDK item changes");
        trait_methods::check(&dir, report);
        types::check(declarations, methods, report);
    } else {
        assert!(report.is_none(), "regenerate rustdoc with make test-parity");
    }
    if report.is_some() {
        fs::write(artifacts().join("surface.tsv"), WITNESSES).unwrap();
        fs::write(artifacts().join("legacy-surface.tsv"), LEGACY).unwrap();
        println!("Deprecated SDK macros with paired examples: 1/1");
        println!("Named SDK items with paired examples: {current}/{current} including {associated} inherent constants");
    }
}
