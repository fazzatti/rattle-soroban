//! Independent count of the user-visible SDK, including macro expansions
//! and re-exports. Read fresh wasm32v1-none rustdoc built with the guests'
//! locked packages. The HTML format is tied to the pinned Rust toolchain.
use super::artifacts;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

fn methods(html: &str) -> impl Iterator<Item = &str> {
    // Exclude trait, deref and blanket impls, even if a method has the
    // same name as an inherent one. Only declarations in this section count.
    let section = html
        .split_once(r#"<h2 id="implementations""#)
        .map_or("", |(_, tail)| tail.split("<h2 id=").next().unwrap());
    section
        .split(r#"<section id="method."#)
        .skip(1)
        .filter_map(|entry| {
            let (name, body) = entry.split_once(r#"" class="method">"#)?;
            (!body.contains(r#"class="stab deprecated""#)
                && !body.contains(r#"class="deprecated""#))
            .then_some(name)
        })
}

fn visit(dir: &Path, all: &mut BTreeSet<String>) {
    for page in fs::read_dir(dir).unwrap() {
        let page = page.unwrap();
        let path = page.path();
        let file = page.file_name();
        let file = file.to_str().unwrap();
        if path.is_dir() {
            if !matches!(file, "xdr" | "internal") {
                visit(&path, all);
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
        for method in methods(&fs::read_to_string(&path).unwrap()) {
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
    visit(&root, &mut public);
    assert_eq!(
        public.len(),
        572,
        "review the rustdoc inventory and SDK version"
    );
    let other: Vec<_> = witnesses
        .keys()
        .copied()
        .filter(|name| !public.contains(*name))
        .collect();
    // Bytes::to_buffer returns this type, which has no standalone page.
    assert_eq!(other, ["BytesBuffer.as_slice"]);

    let mut text = String::new();
    let mut measured = 0;
    for name in &public {
        let example = match witnesses.get(name.as_str()) {
            Some(example) => {
                measured += 1;
                *example
            }
            None => {
                assert!(
                    name.contains(".spec_xdr") || name.starts_with("Val."),
                    "missing {name}"
                );
                "-"
            }
        };
        text.push_str(&format!("{name}\t{example}\n"));
    }
    assert!(
        100 * measured >= 90 * public.len(),
        "SDK coverage fell below 90%"
    );
    assert!(
        measured >= 523,
        "a previously exercised SDK method lost its witness"
    );
    if report {
        fs::write(artifacts().join("public.txt"), text).unwrap();
        println!(
            "Public Wasm SDK methods with typed and runtime witnesses: {measured}/{} ({:.2}%)",
            public.len(),
            100.0 * measured as f64 / public.len() as f64
        );
    }
}

#[test]
fn deprecated_and_trait_methods_cannot_change_the_count() {
    let html = r#"<h2 id="implementations">
        <section id="method.live" class="method">active</section>
        <section id="method.old" class="method"><span class="stab deprecated"></span></section>
        <h2 id="trait-implementations">
        <section id="method.clone" class="method">trait method</section>"#;
    assert_eq!(methods(html).collect::<Vec<_>>(), ["live"]);
}

#[test]
fn a_type_with_only_trait_implementations_has_no_inherent_methods() {
    assert_eq!(
        methods(r#"<section id="method.clone" class="method">"#).count(),
        0
    );
}
