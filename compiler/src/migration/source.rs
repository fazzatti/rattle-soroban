use super::{inside, rules, BuildResult};
use std::{fs, ops::Range, path::Path};
use syn::{spanned::Spanned, Attribute, ImplItem, Item, Visibility};

pub(super) struct Plan {
    pub text: String,
    pub pending: Vec<String>,
}

fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || a.path().is_ident("cfg") && a.parse_args::<syn::Ident>().is_ok_and(|id| id == "test")
    })
}

fn external_test(file: &Path, m: &syn::ItemMod) -> BuildResult<bool> {
    if m.content.is_some() || !m.attrs.is_empty() {
        return Ok(false);
    }
    // The SDK scaffolder sometimes puts #![cfg(test)] in the file
    // itself. The annotation, not the filename, determines inclusion.
    let dir = file.parent().unwrap();
    let path = dir.join(format!("{}.rs", m.ident));
    if !path.is_file() {
        return Ok(false);
    }
    let body = fs::read_to_string(inside(dir, &path)?)?;
    Ok(test_only(&syn::parse_file(&body)?.attrs))
}

fn apply(source: &str, edits: &mut [(Range<usize>, String)]) -> String {
    let mut text = source.to_owned();
    edits.sort_by_key(|e| e.0.start);
    for (range, replacement) in edits.iter().rev() {
        text.replace_range(range.clone(), replacement);
    }
    format!("#![dialect(Rust)]\n#![soroban]\n\n{}\n", text.trim())
}

pub(super) fn translate(file: &Path) -> BuildResult<Plan> {
    let text = fs::read_to_string(file)?;
    let source = text.trim_start_matches('\u{feff}');
    let parsed = syn::parse_file(source)?;
    // syn computes remaining spans relative to the end of the shebang.
    let source = &source[parsed.shebang.as_deref().unwrap_or_default().len()..];
    let mut cleaned = Vec::new();
    for a in &parsed.attrs {
        if a.path().is_ident("no_std") || a.path().is_ident("allow") {
            cleaned.push((a.span().byte_range(), String::new()));
        }
    }
    let mut rules = Vec::new();
    let mut pending = Vec::new();
    let mut methods = Vec::new();
    let mut contract = false;
    for item in &parsed.items {
        // Read the original AST directly. Re-tokenizing large methods just
        // to inspect their outer attributes is unnecessary.
        let attrs: &[Attribute] = match item {
            Item::Const(i) => &i.attrs,
            Item::Enum(i) => &i.attrs,
            Item::Fn(i) => &i.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Macro(i) => &i.attrs,
            Item::Mod(i) => &i.attrs,
            Item::Struct(i) => &i.attrs,
            Item::Trait(i) => &i.attrs,
            Item::Type(i) => &i.attrs,
            Item::Use(i) => &i.attrs,
            _ => &[],
        };
        if test_only(attrs) || matches!(item,Item::Mod(m) if external_test(file,m)?) {
            cleaned.push((item.span().byte_range(), String::new()));
            continue;
        }
        for lint in attrs.iter().filter(|a| a.path().is_ident("allow")) {
            cleaned.push((lint.span().byte_range(), String::new()));
        }
        if let Item::Mod(m) = item {
            return Err(format!(
                "Move production module {} into one SDK contract source before migrating.",
                m.ident
            )
            .into());
        }
        if matches!(item, Item::Struct(_)) && attrs.iter().any(|a| a.path().is_ident("contract")) {
            contract = true;
        }
        let Item::Impl(block) = item else { continue };
        if !attrs.iter().any(|a| a.path().is_ident("contractimpl")) {
            continue;
        }
        for member in &block.items {
            let ImplItem::Fn(f) = member else { continue };
            if test_only(&f.attrs) {
                cleaned.push((f.span().byte_range(), String::new()));
                continue;
            }
            for lint in f.attrs.iter().filter(|a| a.path().is_ident("allow")) {
                cleaned.push((lint.span().byte_range(), String::new()));
            }
            if !matches!(f.vis, Visibility::Public(_)) && f.sig.ident != "__check_auth" {
                continue;
            }
            let at = f.block.brace_token.span.open().byte_range().start;
            let start = source[..at].trim_end().len();
            methods.push(f.sig.ident.to_string());
            let note = if let Some(clauses) = rules::suggest(f) {
                clauses.join("\n        ")
            } else {
                pending.push(f.sig.ident.to_string());
                "// TODO: specify this method's effects and expected result.".to_owned()
            };
            rules.push((start..at, format!("\n        {note}\n    ")));
        }
    }
    if !contract || methods.is_empty() {
        return Err(
            "Expected a #[contract] struct and #[contractimpl] in the same source file.".into(),
        );
    }
    let plain = apply(source, &mut cleaned);
    let original = rattle_soroban::compile_unverified(&plain)?;
    cleaned.extend(rules);
    let proposed = apply(source, &mut cleaned);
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
