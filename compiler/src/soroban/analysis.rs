//! Project checked declarations into source-level names for editor queries.
//! No syntax trees, prover state or internal storage identifiers escape.
use super::*;

#[derive(Debug, Default)]
pub struct SourceAnalysis {
    /// Checked entry points, excluding local helpers and interface declarations.
    pub exports: BTreeSet<String>,
    /// Unambiguous wire names usable in specifications, plus declared slots.
    pub storage: BTreeMap<String, StorageInfo>,
    /// Return type of each ordered external call, indexed by enclosing method.
    pub responses: BTreeMap<String, Vec<String>>,
    /// Event names in numeric contracts, which lack event declarations.
    pub numeric_events: BTreeSet<String>,
}

#[derive(Debug)]
pub struct StorageInfo {
    pub domain: &'static str,
    pub keys: Vec<String>,
    pub value: String,
}

fn spelling(t: &Ty) -> String {
    match t {
        Ty::Void => "()".into(),
        Ty::Bool | Ty::U32 | Ty::I32 | Ty::U64 | Ty::I64 | Ty::U128 | Ty::I128 => {
            format!("{t:?}").to_lowercase()
        }
        Ty::Named(name) => name.clone(),
        Ty::Curve(wrapper) => format!("{wrapper:?}"),
        Ty::BytesN(n) => format!("BytesN<{n}>"),
        Ty::Vec(v) => format!("Vec<{}>", spelling(v)),
        Ty::Option(v) => format!("Option<{}>", spelling(v)),
        Ty::Map(k, v) => format!("Map<{}, {}>", spelling(k), spelling(v)),
        Ty::Result(ok, err) | Ty::LocalResult(ok, err) => {
            format!("Result<{}, {}>", spelling(ok), spelling(err))
        }
        Ty::Tuple(fields) => {
            let items = fields.iter().map(spelling).collect::<Vec<_>>().join(", ");
            let suffix = if fields.len() == 1 { "," } else { "" };
            format!("({items}{suffix})")
        }
        _ => format!("{t:?}"),
    }
}

pub fn analyze(source: &str) -> Res<SourceAnalysis> {
    let program = build(source)?;
    let mut info = SourceAnalysis::default();
    let mut seen = BTreeSet::new();
    for (id, slot) in &program.defs.storage {
        let name = match &slot.layout {
            KeyLayout::Declared | KeyLayout::Executable => id,
            KeyLayout::Tagged(name) | KeyLayout::Symbol(name) => name,
            KeyLayout::Direct => continue,
        };
        // Two distinct keys can have the same text. Match slot_info's
        // uniqueness rule. Never advertise one of them arbitrarily.
        if !seen.insert(name) {
            info.storage.remove(name);
            continue;
        }
        let domain = match slot.domain {
            _ if slot.layout == KeyLayout::Executable => "executable_refs",
            0 => "temporary",
            1 => "persistent",
            _ => "instance",
        };
        info.storage.insert(
            name.clone(),
            StorageInfo {
                domain,
                keys: slot.keys.iter().map(spelling).collect(),
                value: spelling(&slot.value),
            },
        );
    }
    for method in program.methods {
        if program.defs.functions[&method.name].public {
            info.exports.insert(method.name.clone());
        }
        for effect in method.rules.iter().flat_map(|r| &r.effects) {
            if let Op::External(invocation) = &effect.op {
                info.responses
                    .entry(method.name.clone())
                    .or_default()
                    .push(spelling(&invocation.output));
            }
        }
    }
    Ok(info)
}

/// A non-test host import, with ABI types expressed in the source language.
/// The compiler can further specialize generic values at the call site.
#[derive(Debug)]
pub struct HostFunction {
    pub name: &'static str,
    pub parameters: Vec<(&'static str, String)>,
    pub output: String,
    pub documentation: &'static str,
}

/// Enumerate the same host functions accepted in `host::` and `uses`.
pub fn host_functions() -> impl Iterator<Item = HostFunction> {
    host::IMPORTS
        .iter()
        .zip(host::HELP)
        .filter(|(api, _)| api.1 != "t")
        .map(|(api, (names, docs))| {
            let (name, _, _, inputs, ret) = api;
            let parameters = names
                .iter()
                .zip(*inputs)
                .map(|(param, ty)| (*param, spelling(&host::ty(ty))))
                .collect();
            HostFunction {
                name,
                parameters,
                output: spelling(&host::ty(ret)),
                documentation: docs,
            }
        })
}
