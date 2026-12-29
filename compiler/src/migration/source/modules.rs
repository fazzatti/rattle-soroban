//! Turn a Rust crate's module declarations into one self-contained input.
//! Keep the original source slices, including comments and doc attributes.
//! Migration alone resolves files. Ordinary compilation has no filesystem.
use super::{super::cfg::Context, conditional, inside, BuildResult, Range};
use std::{fs, path::Path};
use syn::{spanned::Spanned, Item};

type Edit = (Range<usize>, String);

pub(super) fn load(file: &Path, cfg: &Context) -> BuildResult<String> {
    let root = file.parent().unwrap();
    let text = source(root, file, root, 0, cfg)?;
    text.ok_or_else(|| {
        "A test-only crate or one disabled by cfg cannot be migrated as a contract.".into()
    })
}

fn source(
    root: &Path,
    file: &Path,
    dir: &Path,
    depth: usize,
    cfg: &Context,
) -> BuildResult<Option<String>> {
    let data = fs::read_to_string(file)?;
    let src = data.trim_start_matches('\u{feff}');
    let parsed = syn::parse_file(src)?;
    // syn's spans begin after the shebang, if one was present.
    let src = &src[parsed.shebang.as_deref().unwrap_or_default().len()..];
    let Some(mut active) =
        conditional::filter(src, &parsed, cfg).map_err(|e| format!("{}: {e}", file.display()))?
    else {
        return Ok(None);
    };
    let parsed = if active == src {
        parsed
    } else {
        syn::parse_file(&active)?
    };
    let mut edits = Vec::new();
    for a in &parsed.attrs {
        if a.path().is_ident("no_std") {
            edits.push((a.span().byte_range(), String::new()));
        }
    }
    expand(root, dir, depth, &parsed.items, &mut edits, cfg)?;
    edits.sort_by_key(|e| e.0.start);
    for (range, replacement) in edits.into_iter().rev() {
        active.replace_range(range, &replacement);
    }
    Ok(Some(active))
}

fn expand(
    root: &Path,
    dir: &Path,
    depth: usize,
    items: &[Item],
    edits: &mut Vec<Edit>,
    cfg: &Context,
) -> BuildResult<()> {
    for item in items {
        let Item::Mod(m) = item else { continue };
        let name = m.ident.to_string();
        let name = name.trim_start_matches("r#");
        if depth >= 32 || m.attrs.iter().any(|a| !a.path().is_ident("doc")) {
            return Err(format!("Unsupported production module {name}. Use ordinary Rust modules up to 32 levels deep without path overrides.").into());
        }
        let sub = dir.join(name);
        if let Some((_, nested)) = &m.content {
            expand(root, &sub, depth + 1, nested, edits, cfg)?;
        } else {
            let flat = dir.join(format!("{name}.rs"));
            let nested = sub.join("mod.rs");
            let file = match (flat.exists(), nested.exists()) {
                (true, false) => flat,
                (false, true) => nested,
                _ => {
                    return Err(format!(
                        "Expected exactly one production module {name} at {} or {}.",
                        flat.display(),
                        nested.display()
                    )
                    .into())
                }
            };
            // Reject redirected source files, including loops through an
            // ancestor. A module must be a regular file below src/.
            let path = inside(root, &file)?;
            if path != file {
                return Err(format!("Unexpected redirected module {name}").into());
            }
            let Some(body) = source(root, &file, &sub, depth + 1, cfg)? else {
                edits.push((item.span().byte_range(), String::new()));
                continue;
            };
            edits.push((m.semi.span().byte_range(), format!(" {{\n{body}\n}}")));
        }
    }
    Ok(())
}
