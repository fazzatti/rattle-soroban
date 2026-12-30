//! One-way migration of supported Rust SDK sources. Plan every translation
//! before creating files. Local declarative macros expand as syntax.
//! No cargo metadata, procedural macros or build scripts run.
mod cfg;
mod features;
mod manifest;
mod rules;
mod source;

use super::{BuildResult, USAGE};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

pub(super) fn run(mut args: impl Iterator<Item = String>) -> BuildResult<()> {
    let mut input = None;
    let mut out = None;
    let mut preview = false;
    let mut selection = features::Selection::default();
    while let Some(value) = args.next() {
        match value.as_str() {
            "--package" | "--features" | "--all-features" | "--no-default-features" => {
                selection.parse(&value, &mut args)?;
            }
            "--dry-run" if !preview => preview = true,
            "--out" if out.is_none() => {
                out = Some(PathBuf::from(
                    args.next()
                        .filter(|p| !p.starts_with('-') && !p.is_empty())
                        .ok_or(USAGE)?,
                ))
            }
            p if !p.starts_with('-') && input.is_none() => input = Some(PathBuf::from(p)),
            _ => return Err(USAGE.into()),
        }
    }
    let input = input.unwrap_or_else(|| PathBuf::from("."));
    let input = input
        .canonicalize()
        .map_err(|e| format!("Cannot open {}. {e}", input.display()))?;
    let root = if input.is_dir() {
        input.as_path()
    } else {
        input.parent().unwrap()
    };
    let output = out.unwrap_or_else(|| root.join("rattle"));
    if !preview && fs::symlink_metadata(&output).is_ok() {
        return Err(format!(
            "{} already exists. Use --out with a new directory.",
            output.display()
        )
        .into());
    }
    let projects = manifest::discover(&input, root, &selection)?;
    let mut plans = Vec::new();
    let mut errors = Vec::new();
    let mut names = BTreeSet::new();
    for project in projects {
        let manifest::PackageSource { name, path, .. } = &project;
        // Treat case-only collisions consistently on Linux and macOS.
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(format!(
                "Duplicate contract name {name}. Migrate these packages separately."
            )
            .into());
        }
        match source::translate(&project, root) {
            Ok(plan) => {
                let target = output.join(format!("{name}.rt"));
                println!("  {}  →  {}", path.display(), target.display());
                if !plan.pending.is_empty() {
                    println!("    Add verification rules for {}", plan.pending.join(", "));
                    for name in &plan.pending {
                        if let Some(tip) = rules::review(name) {
                            println!("    Review {name} · {tip}");
                        }
                    }
                }
                plans.push((target, plan.text));
            }
            Err(e) => errors.push(format!("  {}\n    {e}", path.display())),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    if plans.is_empty() {
        return Err(
            "No Rust SDK contracts found. Supply a Soroban Cargo.toml or a contract .rs file."
                .into(),
        );
    }
    if preview {
        println!("\nDry run complete. No files written.");
        return Ok(());
    }
    fs::DirBuilder::new().mode(0o700).create(&output)?;
    for (file, source) in &plans {
        fs::File::create_new(file)?.write_all(source.as_bytes())?;
    }
    println!("\nCreated {} contract source file(s). Review the suggested rules and verify before deploying.",plans.len());
    Ok(())
}

fn inside(root: &Path, relative: &Path) -> BuildResult<PathBuf> {
    let file = root.join(relative);
    let p = file
        .canonicalize()
        .map_err(|e| format!("Cannot find {}. {e}", file.display()))?;
    if !p.starts_with(root) || !p.is_file() {
        return Err(format!("Expected a regular file under {}", root.display()).into());
    }
    Ok(p)
}
