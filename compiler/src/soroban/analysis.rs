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
    /// The names can be used only inside the declaring method.
    pub named_responses: BTreeMap<String, BTreeMap<String, String>>,
    /// Typed library expansions attached to an invocation line. These
    /// describe the requested checks and have no solver status.
    pub expansions: BTreeMap<usize, Vec<String>>,
    /// Event names in numeric contracts, which lack event declarations.
    pub numeric_events: BTreeSet<String>,
}

#[derive(Debug)]
pub struct StorageInfo {
    pub domain: &'static str,
    pub keys: Vec<String>,
    pub value: String,
}

pub(super) fn spelling(t: &Ty) -> String {
    match t {
        Ty::Void => "()".into(),
        Ty::Bool
        | Ty::Char
        | Ty::U8
        | Ty::I8
        | Ty::U16
        | Ty::I16
        | Ty::U32
        | Ty::I32
        | Ty::U64
        | Ty::I64
        | Ty::U128
        | Ty::I128 => format!("{t:?}").to_lowercase(),
        Ty::Named(name) | Ty::LocalRecord(name) | Ty::LocalEnum(name) => name.clone(),
        Ty::GenericEnum(sum) => {
            let ty = sum.source();
            quote::quote!(#ty).to_string()
        }
        Ty::GenericRecord(record) => {
            let ty = record.source();
            quote::quote!(#ty).to_string()
        }
        Ty::Curve(wrapper) => format!("{wrapper:?}"),
        Ty::NonZero(t) => format!("NonZero<{}>", spelling(t)),
        Ty::Wrapping(t) => format!("Wrapping<{}>", spelling(t)),
        Ty::Saturating(t) => format!("Saturating<{}>", spelling(t)),
        Ty::Array(t, n) => format!("[{}; {n}]", spelling(t)),
        Ty::BytesN(n) => format!("BytesN<{n}>"),
        Ty::Boxed(v) => format!("alloc::boxed::Box<{}>", spelling(v)),
        Ty::Pinned(v) => format!("Pin<alloc::boxed::Box<{}>>", spelling(v)),
        Ty::AnyBox(..) => "alloc::boxed::Box<dyn core::any::Any>".into(),
        Ty::HeapVec(v) => format!("alloc::vec::Vec<{}>", spelling(v)),
        Ty::HeapDeque(v) => format!("alloc::collections::VecDeque<{}>", spelling(v)),
        Ty::HeapList(v) => format!("alloc::collections::LinkedList<{}>", spelling(v)),
        Ty::BinaryHeap(v) => format!("alloc::collections::BinaryHeap<{}>", spelling(v)),
        Ty::OwnedText => "alloc::string::String".into(),
        Ty::HeapMap(k, v) => format!(
            "alloc::collections::BTreeMap<{}, {}>",
            spelling(k),
            spelling(v)
        ),
        Ty::HeapSet(k) => format!("alloc::collections::BTreeSet<{}>", spelling(k)),
        Ty::Vec(v) => format!("Vec<{}>", spelling(v)),
        Ty::Option(v) | Ty::LocalOption(v) => format!("Option<{}>", spelling(v)),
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
            KeyLayout::Direct | KeyLayout::Vector | KeyLayout::Map => continue,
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
        for r in method
            .rules
            .iter()
            .chain(method.iteration.iter().flat_map(|it| &it.rules))
        {
            if r.applied.is_some() && !r.text.is_empty() {
                info.expansions
                    .entry(r.line)
                    .or_default()
                    .push(format!("{} {{ {} }}", r.kind, r.text));
            }
            if !r.expansions.is_empty() {
                info.expansions
                    .entry(r.line)
                    .or_default()
                    .extend_from_slice(&r.expansions);
            }
        }
        for effect in method.rules.iter().flat_map(|r| &r.effects) {
            if let Op::External(invocation) = &effect.op {
                if let Some(label) = &effect.reply {
                    info.named_responses
                        .entry(method.name.clone())
                        .or_default()
                        .insert(label.clone(), spelling(&invocation.output));
                }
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
