//! Read the subset of Cargo's manifest that locates contract source. Glob
//! expansion is component-wise so it cannot escape the selected workspace.
use super::{inside, BuildResult};
use glob::Pattern;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Deserialize)]
struct Manifest {
    package: Option<Package>,
    workspace: Option<Workspace>,
    lib: Option<Library>,
    #[serde(default)]
    dependencies: BTreeMap<String, toml::Value>,
}
#[derive(Deserialize)]
struct Package {
    name: String,
}
#[derive(Deserialize)]
struct Library {
    path: Option<PathBuf>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Workspace {
    members: Vec<String>,
    exclude: Vec<String>,
}

fn read(root: &Path) -> BuildResult<Manifest> {
    let path = inside(root, Path::new("Cargo.toml"))?;
    let text =
        fs::read_to_string(&path).map_err(|e| format!("Cannot read {}. {e}", path.display()))?;
    Ok(toml::from_str(&text)
        .map_err(|e| format!("Invalid Cargo manifest at {}. {e}", path.display()))?)
}

fn expand(root: &Path, member: &str) -> BuildResult<Vec<PathBuf>> {
    let mut paths = vec![root.to_owned()];
    for component in Path::new(member).components() {
        if component == Component::CurDir {
            continue;
        }
        let Component::Normal(name) = component else {
            return Err(
                format!("Workspace member must stay under the workspace root: {member}").into(),
            );
        };
        let name = name.to_str().unwrap();
        if name.contains("**") {
            return Err(
                "Specify one directory level per workspace wildcard, for example contracts/*."
                    .into(),
            );
        }
        let pattern = Pattern::new(name)?;
        let mut next = Vec::new();
        for base in paths {
            for entry in fs::read_dir(base)? {
                let e = entry?;
                if e.file_type()?.is_dir() && pattern.matches_path(Path::new(&e.file_name())) {
                    next.push(e.path());
                }
            }
        }
        paths = next;
    }
    if paths.is_empty() {
        return Err(format!("No directories matched workspace member {member}").into());
    }
    Ok(paths)
}

fn validated(name: &str) -> BuildResult<String> {
    if name.is_empty()
        || name.starts_with('-')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(format!("Choose a source or package name with only letters, digits, hyphens or underscores: {name:?}").into());
    }
    Ok(name.to_owned())
}

pub(super) fn discover(path: &Path, root: &Path) -> BuildResult<Vec<(String, PathBuf)>> {
    if path.extension().is_some_and(|s| s == "rs") && path.is_file() {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        // A single source file already has a bounded path component. Support
        // spaces in its name, but never write a hidden or option-like file.
        validated(&name.replace(' ', "_"))?;
        return Ok(vec![(name.to_owned(), path.to_owned())]);
    }
    if !path.is_dir() && !path.ends_with("Cargo.toml") {
        return Err("Supply a directory, Cargo.toml, or Rust source file.".into());
    }
    let manifest = read(root)?;
    let mut roots = BTreeSet::new();
    if manifest.package.is_some() {
        roots.insert(root.to_owned());
    }
    if let Some(workspace) = manifest.workspace {
        let excluded = workspace
            .exclude
            .iter()
            .map(|s| Pattern::new(s))
            .collect::<Result<Vec<_>, _>>()?;
        for member in workspace.members {
            for item in expand(root, &member)? {
                let relative = item.strip_prefix(root)?;
                if !excluded.iter().any(|p| p.matches_path(relative)) {
                    roots.insert(item);
                }
            }
        }
    }
    let mut result = Vec::new();
    for folder in roots {
        let m = read(&folder)?;
        let package = m
            .package
            .ok_or("Workspace members must be Cargo packages")?;
        if !m.dependencies.contains_key("soroban-sdk") {
            println!("  Skip {} (no direct soroban-sdk dependency)", package.name);
            continue;
        }
        let file = m
            .lib
            .and_then(|l| l.path)
            .unwrap_or_else(|| "src/lib.rs".into());
        result.push((validated(&package.name)?, inside(&folder, &file)?));
    }
    Ok(result)
}
