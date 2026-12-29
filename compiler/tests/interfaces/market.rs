//! Unreduced SDK-style entries. Each entry goes in a separate custom
//! section so no importer can depend on definition or section order.
use super::xdr::{
    Limits, ScSpecEntry as E, ScSpecEventDataFormat, ScSpecEventParamLocationV0,
    ScSpecEventParamV0, ScSpecEventV0, ScSpecFunctionInputV0, ScSpecFunctionV0, ScSpecTypeDef as D,
    ScSpecTypeMap, ScSpecTypeOption, ScSpecTypeResult, ScSpecTypeTuple, ScSpecTypeUdt,
    ScSpecTypeVec, ScSpecUdtEnumCaseV0, ScSpecUdtEnumV0, ScSpecUdtErrorEnumCaseV0,
    ScSpecUdtErrorEnumV0, ScSpecUdtStructFieldV0, ScSpecUdtStructV0, ScSpecUdtUnionCaseTupleV0,
    ScSpecUdtUnionCaseV0, ScSpecUdtUnionCaseVoidV0, ScSpecUdtUnionV0, ScSymbol, WriteXdr,
};

pub fn wasm(spec: &[E]) -> Vec<u8> {
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    for entry in spec {
        let mut section = b"\x0econtractspecv0".to_vec();
        section.extend(entry.to_xdr(Limits::none()).unwrap());
        let mut n = section.len();
        wasm.push(0);
        while n >= 128 {
            wasm.push(n as u8 | 128);
            n >>= 7;
        }
        wasm.push(n as u8);
        wasm.extend(section);
    }
    wasm
}

pub fn record(name: &str, field: &str, ty: D) -> E {
    E::UdtStructV0(ScSpecUdtStructV0 {
        name: name.try_into().unwrap(),
        fields: vec![ScSpecUdtStructFieldV0 {
            name: field.try_into().unwrap(),
            type_: ty,
            ..Default::default()
        }]
        .try_into()
        .unwrap(),
        ..Default::default()
    })
}

pub fn udt(name: &str) -> D {
    D::Udt(ScSpecTypeUdt {
        name: name.try_into().unwrap(),
    })
}

pub fn market() -> Vec<E> {
    let pair = D::Tuple(Box::new(ScSpecTypeTuple {
        value_types: vec![udt("::ask::Quote"), udt("bid::Quote")]
            .try_into()
            .unwrap(),
    }));
    let book = D::Map(Box::new(ScSpecTypeMap {
        key_type: Box::new(udt("book::Mode")),
        value_type: Box::new(pair),
    }));
    let history = D::Vec(Box::new(ScSpecTypeVec {
        element_type: Box::new(book),
    }));
    let input = D::Option(Box::new(ScSpecTypeOption {
        value_type: Box::new(history),
    }));
    let output = D::Result(Box::new(ScSpecTypeResult {
        ok_type: Box::new(udt("auction::Report")),
        error_type: Box::new(udt("::auction::Reason")),
    }));
    vec![
        E::FunctionV0(ScSpecFunctionV0 {
            name: ScSymbol("quote".try_into().unwrap()),
            inputs: vec![ScSpecFunctionInputV0 {
                name: "prices".try_into().unwrap(),
                type_: input,
                ..Default::default()
            }]
            .try_into()
            .unwrap(),
            outputs: vec![output].try_into().unwrap(),
            ..Default::default()
        }),
        E::EventV0(ScSpecEventV0 {
            name: "::log::Quote".try_into().unwrap(),
            prefix_topics: vec![ScSymbol("quote".try_into().unwrap())]
                .try_into()
                .unwrap(),
            params: vec![ScSpecEventParamV0 {
                name: "price".try_into().unwrap(),
                type_: udt("bid::Quote"),
                location: ScSpecEventParamLocationV0::Data,
                ..Default::default()
            }]
            .try_into()
            .unwrap(),
            data_format: ScSpecEventDataFormat::SingleValue,
            ..Default::default()
        }),
        record("::bid::Quote", "bid", D::U32),
        record("ask::Quote", "ask", D::I128),
        record("aux::Quote2", "unit", udt("::book::Mode")),
        E::UdtUnionV0(ScSpecUdtUnionV0 {
            name: "::auction::Report".try_into().unwrap(),
            cases: vec![
                ScSpecUdtUnionCaseV0::VoidV0(ScSpecUdtUnionCaseVoidV0 {
                    name: "Pending".try_into().unwrap(),
                    ..Default::default()
                }),
                ScSpecUdtUnionCaseV0::TupleV0(ScSpecUdtUnionCaseTupleV0 {
                    name: "Filled".try_into().unwrap(),
                    type_: vec![udt("bid::Quote"), udt("aux::Quote2")]
                        .try_into()
                        .unwrap(),
                    ..Default::default()
                }),
            ]
            .try_into()
            .unwrap(),
            ..Default::default()
        }),
        E::UdtEnumV0(ScSpecUdtEnumV0 {
            name: "::book::Mode".try_into().unwrap(),
            cases: vec![
                ScSpecUdtEnumCaseV0 {
                    name: "Limit".try_into().unwrap(),
                    value: 4,
                    ..Default::default()
                },
                ScSpecUdtEnumCaseV0 {
                    name: "Auction".try_into().unwrap(),
                    value: 1,
                    ..Default::default()
                },
            ]
            .try_into()
            .unwrap(),
            ..Default::default()
        }),
        E::UdtErrorEnumV0(ScSpecUdtErrorEnumV0 {
            name: "auction::Reason".try_into().unwrap(),
            cases: vec![
                ScSpecUdtErrorEnumCaseV0 {
                    name: "Expired".try_into().unwrap(),
                    value: 19,
                    ..Default::default()
                },
                ScSpecUdtErrorEnumCaseV0 {
                    name: "BadOffer".try_into().unwrap(),
                    value: 3,
                    ..Default::default()
                },
            ]
            .try_into()
            .unwrap(),
            ..Default::default()
        }),
    ]
}

pub fn rejected() -> Vec<(Vec<E>, &'static str)> {
    let item = record("ask::Quote", "item", D::U32);
    let plain = record("Quote", "item", D::U32);
    let absolute = record("::Quote", "item", D::U32);
    vec![
        (
            vec![item.clone(), item.clone()],
            "duplicate qualified SDK type",
        ),
        (
            vec![plain.clone(), absolute.clone()],
            "duplicate qualified SDK type",
        ),
        (vec![absolute, plain], "duplicate qualified SDK type"),
        (
            vec![item.clone(), record("::ask::Quote", "amount", D::Bool)],
            "duplicate qualified SDK type",
        ),
        (
            vec![item.clone(), record("Answer", "price", udt("wrong::Quote"))],
            "undefined qualified SDK type",
        ),
        (
            vec![record("::feed::", "amount", D::U32)],
            "empty last segment",
        ),
        (
            vec![item, record("Answer", "price", udt("feed::"))],
            "empty last segment",
        ),
    ]
}
