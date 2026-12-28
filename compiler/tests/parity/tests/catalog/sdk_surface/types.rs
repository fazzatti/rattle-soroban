//! Pin the public Wasm type declarations separately from the methods.
//! In particular, a new enum variant need not add a method to the SDK.
use super::*;
use std::fmt::Write;

const SHAPES: &str = include_str!("../../../sdk-types.tsv");

fn pages(index: &str) -> impl Iterator<Item = &str> {
    index.split("href=\"").skip(1).filter_map(|s| {
        let page = s.split_once('"')?.0;
        let kind = page.rsplit('/').next()?.split('.').next()?;
        if !matches!(kind, "struct" | "enum" | "union" | "type")
            || page.split('/').any(|s| matches!(s, "internal" | "xdr"))
        {
            return None;
        }
        assert!(
            !page.split('/').any(|s| s == "testutils"),
            "testutils on the Wasm target: {page}"
        );
        Some(page)
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Shape {
    legacy: bool,
    definition: String,
    targets: String,
    variants: String,
}

fn shape(doc: &str) -> Shape {
    // A type alias also has a second declaration for its underlying
    // struct. It is the first declaration whose name is in all.html.
    let (mut raw, rest) = doc
        .split_once(r#"<pre class="rust item-decl"><code>"#)
        .expect("rustdoc item declaration")
        .1
        .split_once("</code></pre>")
        .unwrap();
    let mut text = String::new();
    let mut targets = Vec::new();
    while let Some((before, markup)) = raw.split_once('<') {
        text.push_str(before);
        let (tag, tail) = markup.split_once('>').expect("unclosed declaration tag");
        if let Some((_, value)) = tag.split_once("href=\"") {
            let href = value.split_once('"').unwrap().0;
            targets.push(
                href.strip_prefix("https://doc.rust-lang.org/1.96.0/")
                    .unwrap_or(href),
            );
        }
        raw = tail;
    }
    text.push_str(raw);
    let text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    let definition = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let legacy = rest.starts_with(r#"<span class="item-info"><div class="stab deprecated">"#);
    let mut variants = BTreeSet::new();
    for entry in doc.split(r#"<section id="variant."#).skip(1) {
        let name = entry.split_once('"').unwrap().0;
        assert!(variants.insert(name), "duplicate variant {name}");
    }
    Shape {
        legacy,
        definition,
        targets: if targets.is_empty() {
            "-".into()
        } else {
            targets.join(",")
        },
        variants: variants.into_iter().collect::<Vec<_>>().join(","),
    }
}

pub(super) fn inventory(
    index: &str,
    mut fetch: impl FnMut(&str) -> String,
) -> BTreeMap<String, Shape> {
    let mut found = BTreeMap::new();
    for page in pages(index) {
        assert!(
            found.insert(page.to_owned(), shape(&fetch(page))).is_none(),
            "duplicate page {page}"
        );
    }
    found
}

// These three types have no documented inherent method. The six
// deprecated aliases refer to existing types, not new implementations.
// Record their exact example sites separately from method witnesses.
fn reviewed(page: &str, name: &str) -> (&'static str, String) {
    match page {
        "iter/struct.UnwrappedIter.html" => ("extensions.total", "method:unwrapped".into()),
        "struct.ConversionError.html" => ("extensions.decode", "path:ConversionError".into()),
        "enum.InvokeError.html" => (
            "extensions.invocation_error",
            "path:InvokeError::Abort".into(),
        ),
        "crypto/bn254/type.Fr.html" => ("compat.old_shapes", "path:bn254::Fr::from_u256".into()),
        "crypto/bls12_381/type.Fr.html" => ("compat.old_shapes", "path:old::Fr::from_u256".into()),
        "crypto/bls12_381/type.Fp.html"
        | "crypto/bls12_381/type.Fp2.html"
        | "crypto/bls12_381/type.G1Affine.html"
        | "crypto/bls12_381/type.G2Affine.html" => {
            ("compat.old_shapes", format!("path:old::{name}::from_bytes"))
        }
        _ => panic!("supply a type witness for {page}"),
    }
}

fn reviewed_sites(sample: &str, migrated: bool) -> Vec<BTreeSet<String>> {
    let (pair, entry) = sample.split_once('.').unwrap();
    let mut modules = vec![Module::read(pair, true), Module::read(pair, false)];
    if migrated {
        let file = artifacts()
            .join("source")
            .join(format!("reference-{pair}.rt"));
        modules.push(Module::parse(&annotations::strip(
            fs::read_to_string(file).unwrap(),
        )));
    }
    modules
        .into_iter()
        .map(|mut module| module.functions.remove(entry).unwrap().seen)
        .collect()
}

pub(super) fn check(
    found: BTreeMap<String, Shape>,
    methods: &BTreeMap<&str, &str>,
    report: Option<&Path>,
) {
    let mut expected = BTreeMap::new();
    let mut groups = BTreeMap::new();
    for row in SHAPES.lines() {
        let mut cols = row.split('\t');
        let page = cols.next().unwrap();
        let role = cols.next().unwrap();
        let variants = cols.next().unwrap().to_owned();
        let definition = cols.next().unwrap().to_owned();
        let targets = cols.next().unwrap().to_owned();
        assert_eq!(cols.next(), None);
        let item = Shape {
            legacy: role == "alias",
            definition,
            targets,
            variants,
        };
        assert!(
            expected.insert(page.to_owned(), item).is_none(),
            "duplicate expected type {page}"
        );
        groups.insert(page, role);
    }
    assert_eq!(found, expected, "review the SDK guest type inventory");
    let legacy = super::super::public::LEGACY
        .lines()
        .map(|s| s.split_once('\t').unwrap().0)
        .collect::<BTreeSet<_>>();
    // Prefer the first current method in catalog order. Those calls
    // already have checked Rust receivers and paired host results.
    let mut by_owner = BTreeMap::new();
    for (&method, &example) in methods {
        if !legacy.contains(method) {
            let (owner, _) = method.split_once('.').unwrap();
            by_owner.entry(owner).or_insert((method, example));
        }
    }
    let mut sites = BTreeMap::new();
    let mut output = String::new();
    let mut counts = BTreeMap::new();
    let mut inferred = 0;
    let mut variants = 0;
    let mut names = BTreeSet::new();
    let migrated = report.is_some() && artifacts().join("source").is_dir();
    for (page, item) in &found {
        let role = groups[page.as_str()];
        *counts.entry(role).or_insert(0) += 1;
        variants += item.variants.split(',').filter(|v| !v.is_empty()).count();
        let leaf = page.rsplit('/').next().unwrap();
        let name = leaf.split('.').nth(1).unwrap();
        assert_eq!(role == "alias", leaf.starts_with("type."));
        assert_eq!(leaf.starts_with("enum."), !item.variants.is_empty());
        if !item.legacy {
            assert!(names.insert(name), "ambiguous type {page}");
        }
        let witness = by_owner.get(name).filter(|_| !item.legacy);
        let (source, site, example) = if let Some(&(method, sample)) = witness {
            inferred += 1;
            ("method", method.to_owned(), sample)
        } else {
            let (sample, site) = reviewed(page, name);
            let sources = sites
                .entry(sample)
                .or_insert_with(|| reviewed_sites(sample, migrated));
            for (index, source) in sources.iter().enumerate() {
                assert!(
                    source.contains(&site),
                    "missing {site} in {sample} source {index}"
                );
            }
            ("reviewed", site, sample)
        };
        if let Some(dir) = report {
            assert!(
                dir.join(example).is_file(),
                "missing successful comparison for {page} at {example}"
            );
        }
        writeln!(
            output,
            "{page}\t{role}\t{source}\t{site}\t{example}\t{}\t{}\t{}",
            item.variants, item.definition, item.targets
        )
        .unwrap();
    }
    assert_eq!(
        counts,
        BTreeMap::from([
            ("data", 31),
            ("utility", 5),
            ("service", 18),
            ("generated", 6),
            ("alias", 6)
        ])
    );
    assert_eq!((inferred, found.len() - inferred, variants), (57, 9, 15));
    if report.is_some() {
        fs::write(artifacts().join("sdk-types.tsv"), output).unwrap();
        println!("Wasm SDK type pages: 57 method witnesses, 3 utility examples and 6 legacy aliases. 15 declared variants.");
    }
}

#[cfg(test)]
mod tests {
    use super::{inventory, shape};

    const OUTCOME: &str = r#"<pre class="rust item-decl"><code>pub enum Outcome {
        Good(<a class="primitive" href="core/primitive.u32.html">u32</a>),
        Bad,
    }</code></pre><section id="variant.Good" class="variant"></section>
    <section id="variant.Bad" class="variant"></section>
    <section id="method.old"><span class="item-info"><div class="stab deprecated"></div></span></section>"#;

    #[test]
    fn equal_totals_cannot_hide_page_variant_or_payload_replacements() {
        let index = r#"href="enum.Outcome.html" href="xdr/enum.Raw.html" href="internal/struct.Private.html" href="trait.Other.html""#;
        let original = inventory(index, |_| OUTCOME.into());
        assert_eq!(original.len(), 1);
        let page = &original["enum.Outcome.html"];
        assert!(!page.legacy);
        assert_eq!(page.variants, "Bad,Good");
        assert_eq!(page.definition, "pub enum Outcome { Good(u32), Bad, }");
        assert_eq!(original, inventory(index, |_| OUTCOME.replace('\n', "  ")));
        assert_ne!(
            original,
            inventory(&index.replace("enum.Outcome", "other/enum.Outcome"), |_| {
                OUTCOME.into()
            })
        );
        for changed in [
            OUTCOME.replace("Bad", "No"),
            OUTCOME.replace("u32", "u64"),
            OUTCOME.replace("core/", "other/"),
        ] {
            assert_ne!(original, inventory(index, |_| changed.clone()));
        }
    }

    #[test]
    fn alias_is_distinct_from_the_following_definition() {
        let item = r#"<pre class="rust item-decl"><code>pub type Old = A&lt;B&gt;;</code></pre><span class="item-info"><div class="stab deprecated"></div></span>
        <pre class="rust item-decl"><code>pub struct A;</code></pre>"#;
        let alias = shape(item);
        assert!(alias.legacy);
        assert_eq!(alias.definition, "pub type Old = A<B>;");
        assert_ne!(alias, shape(&item.replace("deprecated", "stable")));
        assert_ne!(alias, shape(&item.replace("A&lt;B", "A&lt;C")));
    }

    #[test]
    #[should_panic(expected = "duplicate page")]
    fn duplicate_page() {
        inventory(
            r#"href="enum.Outcome.html" href="enum.Outcome.html""#,
            |_| OUTCOME.into(),
        );
    }

    #[test]
    #[should_panic(expected = "duplicate variant")]
    fn repeated_variant() {
        shape(&OUTCOME.replace("Bad", "Good"));
    }

    #[test]
    #[should_panic(expected = "testutils on the Wasm target")]
    fn test_only_page() {
        inventory(r#"href="testutils/enum.Outcome.html""#, |_| OUTCOME.into());
    }
}
