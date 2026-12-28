//! The named item table gives one example per trait. Count each required
//! or provided method separately and check its own successful entry point.
//! Rustdoc repeats methods in the foreign-impl section. Do not count them.
use super::{artifacts, fs, Module, Path, WITNESSES};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

fn declarations(html: &str) -> impl Iterator<Item = &str> {
    html.split(r#"<h2 id=""#)
        .skip(1)
        .filter(|section| {
            section.starts_with("required-methods\"") || section.starts_with("provided-methods\"")
        })
        .flat_map(|section| section.split(r#"<section id=""#).skip(1))
        .filter_map(|entry| {
            let id = entry.split_once('"')?.0;
            id.strip_prefix("tymethod.")
                .or_else(|| id.strip_prefix("method."))
        })
}

#[test]
fn trait_declarations_exclude_associated_types_and_foreign_implementations() {
    let html = r#"
        <h2 id="required-associated-types"><section id="associatedtype.Item">
        <h2 id="required-methods"><section id="tymethod.first">
        <h2 id="provided-methods"><section id="method.next">
        <h2 id="foreign-impls"><section id="method.first"><section id="method.next-1">
    "#;
    assert_eq!(declarations(html).collect::<Vec<_>>(), ["first", "next"]);
}

fn witness<'a>(owner: &str, method: &str, sample: &'a str) -> (&'a str, String) {
    let pair = sample.split_once('.').unwrap().0;
    match owner {
        "TokenInterface" | "StellarAssetInterface" | "CustomAccountInterface" => {
            (pair, method.to_owned())
        }
        "Event" if method == "topics" => ("extensions", "record".into()),
        "Fill" => ("random", "batches".into()),
        _ => (pair, sample.split_once('.').unwrap().1.to_owned()),
    }
}

pub(super) fn check(docs: &Path, report: Option<&Path>) {
    let source = artifacts().join("source");
    let mut methods = BTreeSet::new();
    let mut modules = BTreeMap::new();
    let mut out = String::new();
    let mut traits = 0;
    for row in WITNESSES.lines() {
        let (page, rest) = row.split_once('\t').unwrap();
        let leaf = page.rsplit('/').next().unwrap();
        let Some(owner) = leaf
            .strip_prefix("trait.")
            .and_then(|t| t.strip_suffix(".html"))
        else {
            continue;
        };
        traits += 1;
        let (sample, _) = rest.split_once('\t').unwrap();
        let html = fs::read_to_string(docs.join(page)).unwrap();
        for method in declarations(&html) {
            let key = format!("{page}#{method}");
            assert!(methods.insert(key.clone()), "duplicate {key}");
            let (pair, entry) = witness(owner, method, sample);
            let example = format!("{pair}.{entry}");
            let site = match owner {
                "TokenInterface" | "StellarAssetInterface" | "CustomAccountInterface" => {
                    format!("impl:{owner}")
                }
                "UnwrappedEnumerable" | "TryIntoVal" => format!("method:{method}"),
                _ => format!("path:{owner}::{method}"),
            };
            let examples = modules.entry(pair).or_insert_with(|| {
                let mut inputs = vec![Module::read(pair, true), Module::read(pair, false)];
                if report.is_some() && source.is_dir() {
                    let file = if pair == "credits" {
                        source.join("apps/example-credits.rt")
                    } else {
                        source.join(format!("reference-{pair}.rt"))
                    };
                    let text = super::annotations::strip(fs::read_to_string(file).unwrap());
                    inputs.push(Module::parse(&text));
                }
                inputs
            });
            for (i, module) in examples.iter().enumerate() {
                let present = if site.starts_with("impl:") {
                    module.functions[&entry].seen.contains(&site)
                } else {
                    module.sites(&entry).contains(&site)
                };
                assert!(present, "missing {site} for {key} in {example}, source {i}");
            }
            if let Some(dir) = report {
                assert!(
                    dir.join(&example).is_file(),
                    "no successful paired {example} for {key}"
                );
            }
            writeln!(out, "{key}\t{example}\t{site}").unwrap();
        }
    }
    assert_eq!(traits, 27);
    assert_eq!(methods.len(), 48, "review public SDK trait methods");
    if report.is_some() {
        fs::write(artifacts().join("trait-methods.tsv"), out).unwrap();
        println!("SDK trait methods with paired examples: 48/48");
    }
}
