//! Contract interface shared by Stellar CLI, SDK clients and explorers.
use super::*;
use stellar_xdr::*;

fn entry<'a>(key: &str, data: &'a Data, defs: &'a Defs) -> ScSpecEntry {
    let doc = defs.docs.get(key).cloned().unwrap_or_default();
    let child = |id: &str| {
        defs.docs
            .get(&format!("{key}.{id}"))
            .cloned()
            .unwrap_or_default()
    };
    // Declaration order is visible to SDK clients, even though matching
    // an enum by tag does not depend on it.
    let variants = |fallback: Vec<&'a String>| {
        defs.variant_order
            .get(key)
            .map(|v| v.iter().collect())
            .unwrap_or(fallback)
    };
    let name = key.try_into().unwrap();
    match data {
        Data::Struct(fields) | Data::TupleStruct(fields) => {
            ScSpecEntry::UdtStructV0(ScSpecUdtStructV0 {
                name,
                doc,
                fields: fields
                    .iter()
                    .map(|(id, ty)| ScSpecUdtStructFieldV0 {
                        name: id.as_str().try_into().unwrap(),
                        doc: child(id),
                        type_: ty.xdr(),
                    })
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap(),
                ..Default::default()
            })
        }
        Data::Enum(codes, false) => ScSpecEntry::UdtEnumV0(ScSpecUdtEnumV0 {
            name,
            doc,
            cases: variants(codes.keys().collect())
                .into_iter()
                .map(|id| ScSpecUdtEnumCaseV0 {
                    name: id.as_str().try_into().unwrap(),
                    doc: child(id),
                    value: codes[id],
                })
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
            ..Default::default()
        }),
        Data::Enum(codes, true) => ScSpecEntry::UdtErrorEnumV0(ScSpecUdtErrorEnumV0 {
            name,
            doc,
            cases: variants(codes.keys().collect())
                .into_iter()
                .map(|id| ScSpecUdtErrorEnumCaseV0 {
                    name: id.as_str().try_into().unwrap(),
                    doc: child(id),
                    value: codes[id],
                })
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
            ..Default::default()
        }),
        Data::Union(cases) => ScSpecEntry::UdtUnionV0(ScSpecUdtUnionV0 {
            name,
            doc,
            cases: variants(cases.keys().collect())
                .into_iter()
                .map(|id| {
                    let ty = &cases[id];
                    let doc = child(id);
                    let name = id.as_str().try_into().unwrap();
                    if ty.is_empty() {
                        ScSpecUdtUnionCaseV0::VoidV0(ScSpecUdtUnionCaseVoidV0 { name, doc })
                    } else {
                        ScSpecUdtUnionCaseV0::TupleV0(ScSpecUdtUnionCaseTupleV0 {
                            name,
                            doc,
                            type_: ty
                                .iter()
                                .map(Ty::xdr)
                                .collect::<Vec<_>>()
                                .try_into()
                                .unwrap(),
                        })
                    }
                })
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
            ..Default::default()
        }),
    }
}

pub fn encode(program: &Program) -> Vec<u8> {
    let methods = program
        .methods
        .iter()
        .map(|m| (m.name.as_str(), &program.defs.functions[&m.name]));
    specification(&program.defs, methods)
}

pub(super) fn specification<'a>(
    defs: &Defs,
    methods: impl Iterator<Item = (&'a str, &'a super::Signature)>,
) -> Vec<u8> {
    let mut entries: Vec<_> = defs
        .types
        .iter()
        .filter(|(k, _)| !defs.hidden.contains(*k))
        .map(|(k, d)| entry(k, d, defs))
        .collect();
    for (id, e) in &defs.events {
        if defs.hidden.contains(id) {
            continue;
        }
        entries.push(ScSpecEntry::EventV0(ScSpecEventV0 {
            name: id.as_str().try_into().unwrap(),
            doc: defs.docs.get(id).cloned().unwrap_or_default(),
            prefix_topics: e
                .prefixes
                .iter()
                .map(|p| ScSymbol(p.as_str().try_into().unwrap()))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
            params: e
                .fields
                .iter()
                .enumerate()
                .map(|(i, (n, t))| ScSpecEventParamV0 {
                    name: n.as_str().try_into().unwrap(),
                    doc: defs
                        .docs
                        .get(&format!("{id}.{n}"))
                        .cloned()
                        .unwrap_or_default(),
                    type_: t.xdr(),
                    location: if e.topics.contains(&i) {
                        ScSpecEventParamLocationV0::TopicList
                    } else {
                        ScSpecEventParamLocationV0::Data
                    },
                })
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
            data_format: e.format,
            ..Default::default()
        }));
    }
    for (name, s) in methods {
        if !s.public {
            continue;
        }
        entries.push(ScSpecEntry::FunctionV0(ScSpecFunctionV0 {
            doc: defs.docs.get(name).cloned().unwrap_or_default(),
            name: ScSymbol(name.try_into().unwrap()),
            inputs: s
                .inputs(defs.contract.is_some())
                .map(|(id, ty)| ScSpecFunctionInputV0 {
                    name: id.try_into().unwrap(),
                    type_: ty.xdr(),
                    ..Default::default()
                })
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
            outputs: if s.ret == Ty::Void {
                Default::default()
            } else {
                vec![s.ret.xdr()].try_into().unwrap()
            },
        }));
    }
    entries
        .iter()
        .flat_map(|e| e.to_xdr(Limits::none()).unwrap())
        .collect()
}

pub(super) fn metadata(defs: &Defs) -> Vec<u8> {
    defs.metadata
        .iter()
        .flat_map(|(key, val)| {
            ScMetaEntry::ScMetaV0(ScMetaV0 {
                key: key.as_str().try_into().unwrap(),
                val: val.as_str().try_into().unwrap(),
            })
            .to_xdr(Limits::none())
            .unwrap()
        })
        .collect()
}

// Only SDK contract modules shake their specs. Imported interfaces and
// explicit standalone declarations must retain the original wire surface.
pub(super) fn select_exports(defs: &mut Defs, methods: &[Method]) {
    fn visit(ty: &Ty, work: &mut Vec<String>) {
        match ty {
            Ty::Named(name) => work.push(name.clone()),
            Ty::Vec(t) | Ty::Option(t) => visit(t, work),
            Ty::Tuple(ts) => ts.iter().for_each(|t| visit(t, work)),
            Ty::Map(k, v) | Ty::Result(k, v) => {
                visit(k, work);
                visit(v, work);
            }
            _ => {}
        }
    }

    fn scan(code: &[Step], work: &mut Vec<String>) {
        for step in code {
            match step {
                Step::Invoke(f) => work.push(f.clone()),
                Step::If(a, b) | Step::While(a, b) => {
                    scan(a, work);
                    scan(b, work);
                }
                Step::Call(c) => match &c.op {
                    Op::Event(id) | Op::Guard(_, Some(id)) => work.push(id.clone()),
                    Op::Failure => visit(&c.args[0], work),
                    _ => {}
                },
                _ => {}
            }
        }
    }

    let mut work = vec![];
    for (name, sig) in &defs.functions {
        if sig.public {
            work.push(name.clone());
            visit(&sig.ret, &mut work);
            for (_, ty) in &sig.args {
                visit(ty, &mut work);
            }
        }
    }
    let mut used = BTreeSet::new();
    while let Some(n) = work.pop() {
        if !used.insert(n.clone()) {
            continue;
        }
        if let Some(m) = methods.iter().find(|m| m.name == n) {
            scan(&m.code, &mut work);
        }
        if let Some(event) = defs.events.get(&n) {
            for (_, t) in &event.fields {
                visit(t, &mut work);
            }
        }
        match defs.types.get(&n) {
            Some(Data::Struct(fields) | Data::TupleStruct(fields)) => {
                for (_, t) in fields {
                    visit(t, &mut work);
                }
            }
            Some(Data::Union(cases)) => {
                for t in cases.values().flatten() {
                    visit(t, &mut work);
                }
            }
            _ => {}
        }
    }
    defs.hidden = defs
        .types
        .keys()
        .chain(defs.events.keys())
        .filter(|name| !used.contains(*name))
        .cloned()
        .collect();
}
