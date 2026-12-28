//! Independent count of the user-visible SDK, including macro expansions
//! and re-exports. Read fresh wasm32v1-none rustdoc built with the guests'
//! locked packages. The HTML format is tied to the pinned Rust toolchain.
use super::artifacts;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub(super) const LEGACY: &str = include_str!("../../legacy.tsv");

fn methods(html: &str) -> impl Iterator<Item = (&str, bool)> {
    // Exclude trait, deref and blanket impls, even if a method has the
    // same name as an inherent one. Only declarations in this section count.
    let section = html
        .split_once(r#"<h2 id="implementations""#)
        .map_or("", |(_, tail)| tail.split("<h2 id=").next().unwrap());
    section
        .split(r#"<section id="method."#)
        .skip(1)
        .filter_map(|entry| {
            // Rustdoc puts the marker on the section itself when the
            // deprecated method has no documentation (e.g. Logs::log).
            let (name, rest) = entry.split_once(r#"" class=""#)?;
            let (classes, body) = rest.split_once(r#"">"#)?;
            let has_class = |key| classes.split_ascii_whitespace().any(|c| c == key);
            if !has_class("method") {
                return None;
            }
            let deprecated = has_class("deprecated")
                || body.contains(r#"class="stab deprecated""#)
                || body.contains(r#"class="deprecated""#);
            Some((name, deprecated))
        })
}

fn visit(dir: &Path, public: &mut BTreeSet<String>, legacy: &mut BTreeSet<String>) {
    for page in fs::read_dir(dir).unwrap() {
        let page = page.unwrap();
        let path = page.path();
        let file = page.file_name();
        let file = file.to_str().unwrap();
        if path.is_dir() {
            if !matches!(file, "xdr" | "internal") {
                visit(&path, public, legacy);
            }
            continue;
        }
        let Some((kind, ty)) = file
            .strip_suffix(".html")
            .and_then(|name| name.split_once('.'))
        else {
            continue;
        };
        if !matches!(kind, "struct" | "enum" | "union" | "type") {
            continue;
        }
        for (method, deprecated) in methods(&fs::read_to_string(&path).unwrap()) {
            let all = if deprecated {
                &mut *legacy
            } else {
                &mut *public
            };
            let key = format!("{ty}.{method}");
            assert!(
                all.insert(key.clone()),
                "ambiguous SDK method {key} on {path:?}"
            );
        }
    }
}

pub(super) fn check(witnesses: &BTreeMap<&str, &str>, report: bool) {
    let Some(root) = std::env::var_os("RATTLE_PARITY_DOCS").map(PathBuf::from) else {
        assert!(!report, "build SDK rustdoc with make test-parity");
        return;
    };
    let mut public = BTreeSet::new();
    let mut legacy = BTreeSet::new();
    visit(&root, &mut public, &mut legacy);
    assert_eq!(legacy.len(), 7, "review deprecated guest methods");
    assert!(public.is_disjoint(&legacy));
    assert_eq!(
        public.len(),
        583,
        "review the rustdoc inventory and SDK version"
    );
    let other: Vec<_> = witnesses
        .keys()
        .copied()
        .filter(|name| !public.contains(*name) && !legacy.contains(*name))
        .collect();
    // Bytes::to_buffer returns this type, which has no standalone page.
    assert_eq!(other, ["BytesBuffer.as_slice"]);

    for (group, file, names) in [
        ("Public", "public.txt", &public),
        ("Deprecated", "legacy.tsv", &legacy),
    ] {
        let mut text = String::new();
        for name in names {
            let example = witnesses
                .get(name.as_str())
                .unwrap_or_else(|| panic!("no typed, executed SDK witness for {name}"));
            text.push_str(&format!("{name}\t{example}\n"));
        }
        if file == "legacy.tsv" {
            assert_eq!(text, LEGACY, "review the deprecated SDK witnesses");
        }
        if report {
            fs::write(artifacts().join(file), text).unwrap();
            println!(
                "{group} Wasm SDK methods with typed and runtime witnesses: {0}/{0} (100%)",
                names.len()
            );
        }
    }
}

#[test]
fn deprecated_and_trait_methods_cannot_change_the_count() {
    let html = r#"<h2 id="implementations">
        <section id="method.live" class="method">active</section>
        <section id="method.old" class="method"><span class="stab deprecated"></span></section>
        <section id="method.log" class="method deprecated"></section>
        <section id="method.other" class="item"></section>
        <h2 id="trait-implementations">
        <section id="method.clone" class="method">trait method</section>"#;
    assert_eq!(
        methods(html).collect::<Vec<_>>(),
        [("live", false), ("old", true), ("log", true)]
    );
}

#[test]
fn a_type_with_only_trait_implementations_has_no_inherent_methods() {
    assert_eq!(
        methods(r#"<section id="method.clone" class="method">"#).count(),
        0
    );
}
