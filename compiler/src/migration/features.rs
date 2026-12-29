//! Feature activation for the normal dependencies of a single guest.
//! No Cargo metadata invocation, build dependency, dev target or build
//! script is needed to select source for a release migration.
use super::{manifest::Manifest, BuildResult};
use std::collections::{BTreeMap, BTreeSet};

type Set = BTreeSet<String>;

#[derive(Default)]
pub(super) struct Selection {
    pub package: Option<String>,
    pub requested: Option<Set>,
    pub no_default: bool,
    pub all: bool,
}

impl Selection {
    pub fn parse(
        &mut self,
        flag: &str,
        args: &mut impl Iterator<Item = String>,
    ) -> BuildResult<()> {
        let mut value = || {
            args.next()
                .filter(|s| !s.trim().is_empty() && !s.starts_with('-'))
                .ok_or_else(|| format!("Missing value after {flag}."))
        };
        match flag {
            "--package" if self.package.is_none() => self.package = Some(value()?),
            "--features" if self.requested.is_none() => {
                let mut requested = Set::new();
                for group in value()?.split(',') {
                    if group.trim().is_empty() {
                        return Err("Expected a comma or space separated feature list.".into());
                    }
                    for feature in group.split_whitespace() {
                        if feature.contains(':')
                            || feature.contains('?')
                            || feature.matches('/').count() > 1
                            || feature.starts_with('/')
                            || feature.ends_with('/')
                        {
                            return Err(format!("Invalid feature selection {feature}.").into());
                        }
                        requested.insert(feature.to_owned());
                    }
                }
                self.requested = Some(requested);
            }
            "--all-features" if !self.all => self.all = true,
            "--no-default-features" if !self.no_default => self.no_default = true,
            _ => return Err(format!("Duplicate migration option {flag}.").into()),
        }
        if self.all && (self.no_default || self.requested.is_some()) {
            return Err("Use --all-features alone or specify a feature selection.".into());
        }
        Ok(())
    }

    pub fn explicit(&self) -> bool {
        self.package.is_some() || self.no_default || self.all || self.requested.is_some()
    }

    pub fn for_package(&self, name: &str, m: &Manifest, roots: &Set, used: &mut Set) -> Request {
        let known = definitions(m);
        let mut features = Set::new();
        if self.all {
            features.extend(known.keys().cloned());
        }
        for flag in self.requested.iter().flatten() {
            let key = match flag.split_once('/') {
                Some((owner, local)) if roots.contains(owner) => {
                    if owner != name {
                        continue;
                    }
                    local
                }
                Some((alias, _)) if m.dependencies.contains_key(alias) => {
                    features.insert(flag.clone());
                    used.insert(flag.clone());
                    continue;
                }
                _ => flag.as_str(),
            };
            if known.contains_key(key) {
                features.insert(key.to_owned());
                used.insert(flag.clone());
            }
        }
        Request {
            defaults: !self.no_default,
            features,
        }
    }
}

#[derive(Clone)]
pub(super) struct Request {
    pub defaults: bool,
    pub features: Set,
}
impl Request {
    // Two normal dependency paths to the same package enable the union.
    pub fn merge(&mut self, other: Self) -> bool {
        let old = (self.defaults, self.features.len());
        self.defaults |= other.defaults;
        self.features.extend(other.features);
        old != (self.defaults, self.features.len())
    }
}

fn definitions(m: &Manifest) -> BTreeMap<String, Vec<String>> {
    let mut defs = m.features.clone();
    let hidden = m
        .features
        .values()
        .flatten()
        .filter_map(|k| k.strip_prefix("dep:"))
        .collect::<BTreeSet<_>>();
    for (alias, dep) in &m.dependencies {
        if dep.optional && !hidden.contains(alias.as_str()) {
            defs.entry(alias.clone())
                .or_insert_with(|| vec![format!("dep:{alias}")]);
        }
    }
    defs
}

#[derive(Default)]
pub(super) struct Active {
    pub names: Set,
    pub optional: Set,
    pub forwarded: BTreeMap<String, Set>,
}

pub(super) fn resolve(m: &Manifest, request: &Request) -> BuildResult<Active> {
    let defs = definitions(m);
    let mut pending = request.features.iter().cloned().collect::<Vec<_>>();
    if request.defaults && defs.contains_key("default") {
        pending.push("default".into());
    }
    let mut active = Active::default();
    while let Some(key) = pending.pop() {
        if let Some(alias) = key.strip_prefix("dep:") {
            if m.dependencies.get(alias).is_none_or(|d| !d.optional) {
                return Err(format!("Feature {key} must name an optional dependency.").into());
            }
            active.optional.insert(alias.to_owned());
        } else if let Some((name, feature)) = key.split_once('/') {
            let alias = name.strip_suffix('?').unwrap_or(name);
            let dep = m
                .dependencies
                .get(alias)
                .ok_or_else(|| format!("Unknown dependency {alias} in feature {key}."))?;
            let weak = alias != name;
            if feature.is_empty()
                || feature.contains(['/', ':', '?', ','])
                || feature.contains(char::is_whitespace)
                || (weak && !dep.optional)
            {
                return Err(format!("Invalid dependency feature {key}.").into());
            }
            if !weak && dep.optional {
                active.optional.insert(alias.to_owned());
                if defs.contains_key(alias) && !m.features.contains_key(alias) {
                    pending.push(alias.to_owned());
                }
            }
            // Weak requests remain dormant unless a different edge enables
            // the dependency. This is independent of feature declaration order.
            active
                .forwarded
                .entry(alias.to_owned())
                .or_default()
                .insert(feature.to_owned());
        } else if active.names.insert(key.clone()) {
            let edges = defs
                .get(&key)
                .ok_or_else(|| format!("Unknown feature {key}."))?;
            pending.extend(edges.iter().cloned());
        }
    }
    Ok(active)
}
