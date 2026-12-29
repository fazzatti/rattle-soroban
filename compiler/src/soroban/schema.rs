//! One source of SDK spec entries for both generated spec_xdr functions
//! and the reduced interface stored in a compiled contract.
use super::*;
use stellar_xdr::*;
mod raw;
pub(super) use raw::Origins;

pub(super) fn entry<'a>(key: &str, data: &'a Data, defs: &'a Defs) -> ScSpecEntry {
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

pub(super) fn event(id: &str, e: &super::Event, defs: &Defs) -> ScSpecEntry {
    ScSpecEntry::EventV0(ScSpecEventV0 {
        name: id.try_into().unwrap(),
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
    })
}

pub(super) fn function(name: &str, s: &super::Signature, defs: &Defs) -> ScSpecEntry {
    function_doc(name, s, defs, name)
}

fn function_doc(name: &str, s: &super::Signature, defs: &Defs, key: &str) -> ScSpecEntry {
    ScSpecEntry::FunctionV0(ScSpecFunctionV0 {
        doc: defs.docs.get(key).cloned().unwrap_or_default(),
        name: ScSymbol(name.try_into().unwrap()),
        inputs: s
            .inputs(!defs.contracts.is_empty())
            .map(|(id, ty)| ScSpecFunctionInputV0 {
                name: id.try_into().unwrap(),
                type_: ty.xdr(),
                ..Default::default()
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
        outputs: if !s.has_output {
            Default::default()
        } else {
            vec![s.ret.xdr()].try_into().unwrap()
        },
    })
}
