use super::{inside, rules, BuildResult};
mod conditional;
mod libraries;
mod modules;
use std::{ops::Range, path::Path};
use syn::ext::IdentExt;
use syn::{ImplItem, Item};

pub(super) struct Plan {
    pub text: String,
    pub pending: Vec<String>,
}

fn apply(source: &str, edits: &mut [(Range<usize>, String)]) -> String {
    let mut text = source.to_owned();
    edits.sort_by_key(|e| e.0.start);
    for (range, replacement) in edits.iter().rev() {
        text.replace_range(range.clone(), replacement);
    }
    format!("#![dialect(Rust)]\n#![soroban]\n\n{}\n", text.trim())
}

fn flatten<'a>(items: &'a [Item], all: &mut Vec<&'a Item>) {
    for item in items {
        if let Item::Mod(m) = item {
            flatten(&m.content.as_ref().unwrap().1, all);
        } else {
            all.push(item);
        }
    }
}

fn defaults(t: &syn::ItemTrait) -> impl Iterator<Item = (&syn::Ident, &syn::Block)> {
    t.items.iter().filter_map(|item| match item {
        syn::TraitItem::Fn(f) => f.default.as_ref().map(|body| (&f.sig.ident, body)),
        _ => None,
    })
}

pub(super) fn translate(
    package: &super::manifest::PackageSource,
    root: &Path,
) -> BuildResult<Plan> {
    let input = libraries::link(package, root)?;
    let source = input.as_str();
    let parsed = syn::parse_file(source)?;
    let mut items = Vec::new();
    flatten(&parsed.items, &mut items);
    let mut rules = Vec::new();
    let mut pending = Vec::new();
    let mut methods = Vec::new();
    // A local declarative macro can generate the entire contract. Keep
    // the invocation intact and let the compiler check the expanded items.
    let local_macros = items
        .iter()
        .any(|i| matches!(i, Item::Macro(m) if m.mac.path.is_ident("macro_rules")));
    let generated = local_macros
        && items
            .iter()
            .any(|i| matches!(i, Item::Macro(m) if m.ident.is_none()));
    if !generated
        && (!items.iter().any(|i| matches!(i, Item::Struct(_)))
            || !items.iter().any(|i| matches!(i, Item::Impl(_))))
    {
        return Err("Expected a #[contract] struct and #[contractimpl] in the same source file or its modules.".into());
    }
    let plain = apply(source, &mut []);
    // The compiler has already resolved modules, public visibility, imported
    // attributes, trait defaults and overrides. Only edit actual entry points.
    let mut exports = rattle_soroban::analyze_source(&plain)?.exports;

    let mut suggest = |id: &syn::Ident, block: &syn::Block, sig: Option<&syn::Signature>| {
        let at = block.brace_token.span.open().byte_range().start;
        let start = source[..at].trim_end().len();
        methods.push(id.unraw().to_string());
        let inferred = rules::suggest(block)
            .or_else(|| rules::sdk::suggest(sig?, block, !local_macros, &items));
        let note = if let Some(clauses) = inferred {
            clauses.join("\n        ")
        } else {
            pending.push(id.unraw().to_string());
            "// TODO: specify this method's effects and expected result.".to_owned()
        };
        rules.push((start..at, format!("\n        {note}\n    ")));
    };
    for item in &items {
        let Item::Impl(block) = item else { continue };
        // A plain impl can have a public inherent method whose name is
        // also exported by the contract. Only annotated impls export.
        if block.attrs.iter().all(|attr| attr.path().is_ident("doc")) {
            continue;
        }
        for member in &block.items {
            if let ImplItem::Fn(f) = member {
                if exports.remove(&f.sig.ident.unraw().to_string()) {
                    suggest(&f.sig.ident, &f.block, Some(&f.sig));
                }
            }
        }
    }
    for item in &items {
        let Item::Trait(t) = item else { continue };
        // A private value trait may define a method with the same name
        // as an inherited SDK export. It never supplies the export body.
        if t.attrs.iter().all(|attr| attr.path().is_ident("doc")) {
            continue;
        }
        for (id, body) in defaults(t) {
            if exports.remove(&id.unraw().to_string()) {
                suggest(id, body, None);
            }
        }
    }
    // Keep any future SDK export forms visible to the reviewer even if
    // this migration pass has no editable method body for them.
    methods.extend(exports.iter().cloned());
    pending.extend(exports);
    let original = rattle_soroban::compile_unverified(&plain)?;
    let proposed = apply(source, &mut rules);
    let (body, pending) = select(plain, proposed, &original.wasm, methods, pending)?;
    let text = body.replacen(
        "#![soroban]\n",
        "#![soroban]\n\n// Review the suggested rules against your intended behavior.\n",
        1,
    );
    Ok(Plan { text, pending })
}

// Proof syntax must never change the executable. This compares two Rattle
// builds. The independent comparison with Rust lives in tests/parity/.
fn select(
    plain: String,
    proposed: String,
    original: &[u8],
    methods: Vec<String>,
    pending: Vec<String>,
) -> BuildResult<(String, Vec<String>)> {
    match rattle_soroban::compile_unverified(&proposed) {
        Ok(c) if c.wasm == original => Ok((proposed, pending)),
        Ok(_) => Err("Suggested rules changed the generated Wasm.".into()),
        Err(_) => {
            // Preserve usable code if a suggested expression isn't a valid
            // proof term for its type. Require a human review of every method.
            let notes = format!(
                "\n// TODO: specify the following methods before verification.\n// {}\n",
                methods.join(", ")
            );
            Ok((plain + &notes, methods))
        }
    }
}

#[cfg(test)]
#[path = "../../tests/internal/migration.rs"]
mod tests;
