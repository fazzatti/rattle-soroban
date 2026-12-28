//! Read the Cargo declarations needed to select guest source. Glob
//! expansion is component-wise so it cannot escape the selected workspace.
use super::{
    cfg::Context,
    features::{self, Request, Selection},
    inside, BuildResult,
};
use glob::Pattern;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

type Dependencies = BTreeMap<String, Dependency>;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct Dependency {
    package: Option<String>,
    path: Option<String>,
    workspace: bool,
    pub optional: bool,
    #[serde(alias = "default_features")]
    default_features: Option<bool>,
    features: BTreeSet<String>,
    #[serde(skip)]
    inactive: bool,
}

// A version string is a required, external dependency with default features.
fn dependencies<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Dependencies, D::Error> {
    BTreeMap::<String, toml::Value>::deserialize(deserializer)?
        .into_iter()
        .map(|(alias, spec)| {
            let parsed = if spec.is_str() {
                Dependency::default()
            } else {
                spec.try_into()
                    .map_err(<D::Error as serde::de::Error>::custom)?
            };
            Ok((alias, parsed))
        })
        .collect()
}

#[derive(Deserialize)]
pub(super) struct Manifest {
    package: Option<Package>,
    workspace: Option<Workspace>,
    lib: Option<Library>,
    #[serde(default)]
    bin: Vec<toml::Table>,
    #[serde(default, deserialize_with = "dependencies")]
    pub dependencies: Dependencies,
    #[serde(default)]
    pub features: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    target: BTreeMap<String, Target>,
    #[serde(default)]
    profile: BTreeMap<String, toml::Value>,
}
#[derive(Deserialize)]
struct Target {
    #[serde(default, deserialize_with = "dependencies")]
    dependencies: Dependencies,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    autobins: Option<bool>,
    autolib: Option<bool>,
}
#[derive(Deserialize)]
struct Library {
    name: Option<String>,
    path: Option<PathBuf>,
    #[serde(default, rename = "crate-type")]
    kinds: Vec<String>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Workspace {
    members: Vec<String>,
    exclude: Vec<String>,
    #[serde(deserialize_with = "dependencies")]
    dependencies: Dependencies,
}

fn package_file(root: &Path, source: &Path) -> BuildResult<PathBuf> {
    let path = inside(root, source)?;
    if path != root.join(source) {
        return Err(format!("Unexpected redirected package file {}", source.display()).into());
    }
    Ok(path)
}

fn read(root: &Path) -> BuildResult<Manifest> {
    let path = package_file(root, Path::new("Cargo.toml"))?;
    let text =
        fs::read_to_string(&path).map_err(|e| format!("Cannot read {}. {e}", path.display()))?;
    let mut m: Manifest = toml::from_str(&text)
        .map_err(|e| format!("Invalid Cargo manifest at {}. {e}", path.display()))?;
    for (target, section) in std::mem::take(&mut m.target) {
        if section.dependencies.is_empty() {
            continue;
        }
        let enabled = Context::target(&target)?;
        for (name, mut dep) in section.dependencies {
            dep.inactive = !enabled;
            // Retain the names of platform-specific optional dependencies
            // for feature resolution, but never read an inactive path.
            if let Some(existing) = m.dependencies.get_mut(&name) {
                if !enabled {
                    continue;
                }
                if !existing.inactive {
                    if existing.path != dep.path
                        || existing.package != dep.package
                        || existing.workspace != dep.workspace
                        || existing.optional != dep.optional
                        || existing.default_features != dep.default_features
                    {
                        return Err(format!(
                            "Conflicting active dependency declarations for {name}."
                        )
                        .into());
                    }
                    existing.features.extend(dep.features);
                    continue;
                }
            }
            m.dependencies.insert(name, dep);
        }
    }
    Ok(m)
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

pub(super) struct PackageSource {
    pub name: String,
    pub crate_name: Option<String>,
    pub path: PathBuf,
    pub directory: PathBuf,
    pub cfg: Context,
    pub aliases: BTreeMap<String, String>,
    pub libraries: BTreeMap<String, PackageSource>,
}

fn library_name(package: &str, lib: Option<&Library>) -> String {
    lib.and_then(|l| l.name.clone())
        .unwrap_or_else(|| package.replace('-', "_"))
}

fn library_path(dir: &Path, manifest: &Manifest) -> BuildResult<PathBuf> {
    // A local dependency still has to supply a real library target even
    // when it was skipped as a binary during workspace root selection.
    let lib = manifest.lib.as_ref();
    if lib.is_none()
        && manifest
            .package
            .as_ref()
            .is_some_and(|p| p.autolib == Some(false))
    {
        return Err(format!(
            "Expected a [lib] target with autolib=false in {}",
            dir.display()
        )
        .into());
    }
    let src = lib
        .and_then(|l| l.path.as_deref())
        .unwrap_or_else(|| Path::new("src/lib.rs"));
    package_file(dir, src)
}

// A client or integration tool can depend on the SDK and even on a guest.
// Recognize binary-only packages before collecting library edges. Never
// read a binary's contents, follow a redirected source directory or treat
// a missing library by itself as evidence that a package is a tool.
fn binary_only(dir: &Path, package: &Package, manifest: &Manifest) -> BuildResult<bool> {
    fn kind(path: &Path) -> std::io::Result<Option<fs::FileType>> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            result => result.map(|m| Some(m.file_type())),
        }
    }
    if manifest.lib.is_some() {
        return Ok(false);
    }
    let declared = !manifest.bin.is_empty();
    let src = dir.join("src");
    let Some(folder) = kind(&src)? else {
        return Ok(declared);
    };
    if !folder.is_dir() || (package.autolib != Some(false) && kind(&src.join("lib.rs"))?.is_some())
    {
        return Ok(false);
    }
    if declared || package.autobins == Some(false) {
        return Ok(declared);
    }
    if kind(&src.join("main.rs"))?.is_some_and(|t| t.is_file()) {
        return Ok(true);
    }
    let bin = src.join("bin");
    if kind(&bin)?.is_some_and(|t| t.is_dir()) {
        for entry in fs::read_dir(bin)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            if (ty.is_file() && path.extension().is_some_and(|ext| ext == "rs"))
                || (ty.is_dir() && kind(&path.join("main.rs"))?.is_some_and(|t| t.is_file()))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

// Resolve only direct filesystem components below the selected root.
// Check each before following a later ".." so a link cannot change its meaning.
fn directory(root: &Path, base: &Path, value: &str, check: bool) -> BuildResult<PathBuf> {
    let mut path = base.to_owned();
    for part in Path::new(value).components() {
        match part {
            Component::Normal(item) => {
                path.push(item);
                if check && !fs::symlink_metadata(&path)?.is_dir() {
                    return Err(format!(
                        "Expected a directory without symlinks at {}",
                        path.display()
                    )
                    .into());
                }
            }
            Component::CurDir => {}
            Component::ParentDir if path != root => {
                path.pop();
            }
            _ => {
                return Err(
                    format!("Local dependency must stay under the workspace root: {value}").into(),
                )
            }
        }
    }
    Ok(path)
}

struct Links<'a> {
    root: &'a Path,
    shared: &'a Dependencies,
    debug: Option<bool>,
    ids: BTreeMap<PathBuf, String>,
    requested: BTreeMap<PathBuf, Request>,
    visiting: BTreeSet<PathBuf>,
    sources: BTreeMap<String, PackageSource>,
}

struct Imports {
    aliases: BTreeMap<String, String>,
    cfg: Context,
}

impl Links<'_> {
    fn dependencies(
        &mut self,
        dir: &Path,
        manifest: &Manifest,
        request: &Request,
    ) -> BuildResult<Imports> {
        let mut aliases = BTreeMap::new();
        let mut active = features::resolve(manifest, request)?;
        for (alias, local) in &manifest.dependencies {
            if local.inactive || local.optional && !active.optional.contains(alias) {
                if alias == "soroban-sdk" && self.visiting.len() == 1 {
                    return Err(
                        "The selected package requires an active soroban-sdk dependency.".into(),
                    );
                }
                continue;
            }
            let (base, spec) = if local.workspace {
                let Some(inherited) = self.shared.get(alias) else {
                    // Standalone Soroban packages often inherit only the SDK.
                    // Resolve every other workspace dependency at its root.
                    if alias == "soroban-sdk" {
                        continue;
                    }
                    return Err(format!(
                        "Cannot resolve inherited {alias}. Select its workspace manifest."
                    )
                    .into());
                };
                (self.root, inherited)
            } else {
                (dir, local)
            };
            let Some(path) = spec.path.as_deref() else {
                continue;
            };
            if local.workspace
                && local.default_features == Some(false)
                && spec.default_features != Some(false)
            {
                return Err(format!(
                    "Disable default features for {alias} in workspace.dependencies."
                )
                .into());
            }
            let mut features = active.forwarded.remove(alias).unwrap_or_default();
            features.extend(spec.features.iter().chain(&local.features).cloned());
            let defaults = local
                .default_features
                .or(spec.default_features)
                .unwrap_or(true);
            let name = spec.package.as_deref().unwrap_or(alias);
            let folder = directory(self.root, base, path, true)?;
            let id = self.include(folder, name, Request { defaults, features })?;
            let rust = alias.replace('-', "_");
            if syn::parse_str::<syn::Ident>(&rust).is_err() || aliases.insert(rust, id).is_some() {
                return Err(format!("Ambiguous or invalid local crate name {alias}").into());
            }
        }
        let cfg = Context {
            features: Some(active.names),
            debug: self.debug,
        };
        Ok(Imports { aliases, cfg })
    }

    fn include(&mut self, path: PathBuf, name: &str, mut request: Request) -> BuildResult<String> {
        if self.visiting.contains(&path) {
            return Err(format!("Cyclic dependency at {name}").into());
        }
        let m = read(&path)?;
        if m.package.as_ref().is_none_or(|p| p.name != name) {
            return Err(format!("Expected package {name} at {}", path.display()).into());
        }
        let id = if let Some(id) = self.ids.get(&path) {
            let prior = self.requested.get_mut(&path).unwrap();
            if !prior.merge(request) {
                return Ok(id.clone());
            }
            request = prior.clone();
            id.clone()
        } else {
            if self.ids.len() >= 64 {
                return Err("At most 64 local dependencies per contract".into());
            }
            let id = format!("__rattle_dep{}", self.ids.len());
            self.ids.insert(path.clone(), id.clone());
            self.requested.insert(path.clone(), request.clone());
            id
        };
        self.visiting.insert(path.clone());
        let Imports { aliases, cfg } = self.dependencies(&path, &m, &request)?;
        self.visiting.remove(&path);
        self.sources.insert(
            id.clone(),
            PackageSource {
                name: name.to_owned(),
                crate_name: Some(library_name(name, m.lib.as_ref())),
                path: library_path(&path, &m)?,
                directory: path,
                aliases,
                cfg,
                libraries: BTreeMap::new(),
            },
        );
        Ok(id)
    }

    // A later feature request may activate an edge to an already visited
    // package. Confirm the final graph is acyclic even in that case.
    fn check(&self) -> BuildResult<()> {
        let mut done = BTreeSet::new();
        while done.len() < self.sources.len() {
            let initial = done.len();
            for (id, lib) in &self.sources {
                if lib.aliases.values().all(|key| done.contains(key)) {
                    done.insert(id.clone());
                }
            }
            if initial == done.len() {
                return Err("Cyclic dependency after feature selection.".into());
            }
        }
        Ok(())
    }
}

pub(super) fn discover(
    path: &Path,
    root: &Path,
    selection: &Selection,
) -> BuildResult<Vec<PackageSource>> {
    if path.extension().is_some_and(|s| s == "rs") && path.is_file() {
        if selection.explicit() {
            return Err("Select a Cargo manifest to use package or feature options.".into());
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        // A single source file already has a bounded path component. Support
        // spaces in its name, but never write a hidden or option-like file.
        validated(&name.replace(' ', "_"))?;
        return Ok(vec![PackageSource {
            name: name.to_owned(),
            crate_name: None,
            path: path.to_owned(),
            directory: root.to_owned(),
            cfg: Context {
                features: None,
                debug: Some(false),
            },
            aliases: BTreeMap::new(),
            libraries: BTreeMap::new(),
        }]);
    }
    if !path.is_dir() && !path.ends_with("Cargo.toml") {
        return Err("Supply a directory, Cargo.toml, or Rust source file.".into());
    }
    let manifest = read(root)?;
    let release = manifest.profile.get("release");
    let debug = if release.and_then(|r| r.get("package")).is_some() {
        None
    } else {
        Some(
            release
                .and_then(|r| r.get("debug-assertions"))
                .map(|v| {
                    v.as_bool()
                        .ok_or("Expected boolean profile.release.debug-assertions.")
                })
                .transpose()?
                .unwrap_or(false),
        )
    };
    let mut roots = BTreeSet::new();
    if manifest.package.is_some() {
        roots.insert(root.to_owned());
    }
    let mut shared = BTreeMap::new();
    if let Some(workspace) = manifest.workspace {
        shared = workspace.dependencies;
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
    let mut selected = Vec::new();
    let mut linked = BTreeSet::new();
    let mut entries = BTreeSet::new();
    for folder in roots {
        let m = read(&folder)?;
        let package = m
            .package
            .as_ref()
            .ok_or("Workspace members must be Cargo packages")?;
        if selection
            .package
            .as_ref()
            .is_some_and(|name| name != &package.name)
        {
            continue;
        }
        if m.dependencies.get("soroban-sdk").is_none_or(|d| d.inactive) {
            println!("  Skip {} (no direct soroban-sdk dependency)", package.name);
            continue;
        }
        if binary_only(&folder, package, &m)? {
            if selection.package.is_some() {
                return Err(format!(
                    "Package {} has binary targets but no library to migrate.",
                    package.name
                )
                .into());
            }
            println!("  Skip {} (binary targets only)", package.name);
            continue;
        }
        // A workspace library which is optional for a guest must not
        // become a new contract when its feature is disabled. Identify it
        // lexically without touching any disabled dependency path.
        for (alias, local) in &m.dependencies {
            let (base, spec) = if local.workspace {
                let Some(inherited) = shared.get(alias) else {
                    continue;
                };
                (root, inherited)
            } else {
                (folder.as_path(), local)
            };
            if let Some(path) = spec.path.as_deref() {
                if let Ok(dep) = directory(root, base, path, false) {
                    if dep != folder {
                        linked.insert(dep);
                    }
                }
            }
        }
        if m.lib
            .as_ref()
            .is_some_and(|l| l.kinds.iter().any(|t| t == "cdylib"))
        {
            entries.insert(folder.clone());
        }
        selected.push((folder, m));
    }
    if let Some(name) = &selection.package {
        if selected.is_empty() {
            return Err(format!("No Soroban package named {name}.").into());
        }
    }
    let roots = selected
        .iter()
        .filter(|(dir, _)| entries.contains(dir) || !linked.contains(dir))
        .map(|(_, m)| m.package.as_ref().unwrap().name.clone())
        .collect::<BTreeSet<_>>();
    if roots.is_empty() && !selected.is_empty() {
        return Err("Cyclic dependency between workspace packages.".into());
    }
    let mut result = vec![];
    let mut used = BTreeSet::new();
    let mut included = BTreeSet::new();
    for (folder, m) in selected {
        if linked.contains(&folder) && !entries.contains(&folder) {
            continue;
        }
        let name = &m.package.as_ref().unwrap().name;
        let request = selection.for_package(name, &m, &roots, &mut used);
        let mut graph = Links {
            root,
            shared: &shared,
            debug,
            ids: BTreeMap::new(),
            requested: BTreeMap::new(),
            visiting: BTreeSet::from([folder.clone()]),
            sources: BTreeMap::new(),
        };
        let Imports { aliases, cfg } = graph.dependencies(&folder, &m, &request)?;
        graph.check()?;
        included.extend(graph.ids.into_keys());
        result.push(PackageSource {
            name: validated(name)?,
            crate_name: Some(library_name(name, m.lib.as_ref())),
            path: library_path(&folder, &m)?,
            directory: folder,
            aliases,
            cfg,
            libraries: graph.sources,
        });
    }
    for feature in selection.requested.iter().flatten() {
        if !used.contains(feature) {
            return Err(format!("Unknown feature {feature} in the selected package(s).").into());
        }
    }
    result.retain(|p| entries.contains(&p.directory) || !included.contains(&p.directory));
    Ok(result)
}
