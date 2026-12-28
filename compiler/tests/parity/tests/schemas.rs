//! Compare every byte with Rust and independently inspect the raw XDR.
use super::Pair;
use soroban_sdk::{
    contracttype,
    xdr::{
        Limits, ReadXdr, ScSpecEntry as Entry, ScSpecTypeDef as Type, ScSpecUdtUnionCaseV0 as Case,
        ScVal,
    },
};

#[contracttype]
#[derive(Clone)]
struct Award {
    amount: u32,
    lot: u32,
}

fn read(p: &Pair, name: &str) -> Entry {
    let ScVal::Bytes(bytes) = p.compare(name, ()).unwrap() else {
        panic!("schema must contain XDR")
    };
    Entry::from_xdr(bytes.0.as_slice(), Limits::none()).unwrap()
}

fn award(ty: &Type) {
    let Type::Udt(udt) = ty else {
        panic!("expected a nested award")
    };
    assert_eq!(udt.name.as_slice(), b"::reference_schemas::bidding::Award");
}

#[test]
fn a_client_with_a_default_calls_the_target_and_has_a_qualified_spec_owner() {
    let p = Pair::new("schemas");
    let Entry::FunctionV0(f) = read(&p, "price_schema") else {
        panic!()
    };
    assert_eq!(f.name.0.as_slice(), b"low");
    assert_eq!(f.inputs.len(), 1);
    assert_eq!(f.inputs[0].name.as_slice(), b"amount");
    assert_eq!(f.inputs[0].type_, Type::U64);
    assert_eq!(f.outputs.as_slice(), &[Type::U32]);
    // Arithmetic::low keeps the low word. The local default would give 99.
    let target = super::cross::target(&p, "arithmetic");
    p.returns("remote_price", (target, u64::MAX), u32::MAX);
}

#[test]
fn exported_schemas_preserve_rust_names_and_input_documentation() {
    let p = Pair::new("schemas");
    p.returns("quote", (13u32, 47u32), 47u32);
    let example = Award {
        lot: 42,
        amount: 123,
    };
    p.returns("award", (example.clone(),), example);
    let Entry::FunctionV0(quote) = read(&p, "quote_schema") else {
        panic!()
    };
    assert_eq!(quote.name.0.as_slice(), b"quote");
    assert_eq!(quote.doc.as_slice(), b"Quote one winning lot.");
    assert_eq!(quote.inputs[0].name.as_slice(), b"lot");
    assert_eq!(quote.inputs[1].name.as_slice(), b"price");
    assert_eq!(quote.outputs.as_slice(), &[Type::U32]);
    let Entry::FunctionV0(method) = read(&p, "award_schema") else {
        panic!()
    };
    assert_eq!(method.inputs.len(), 1);
    award(&method.inputs[0].type_);
    award(&method.outputs[0]);
}

#[test]
fn generated_type_error_and_event_entries_have_absolute_names_before_reduction() {
    let p = Pair::new("schemas");
    let Entry::UdtStructV0(data) = read(&p, "lot_type") else {
        panic!()
    };
    assert_eq!(data.name.as_slice(), b"::reference_schemas::bidding::Award");
    assert_eq!(data.fields[0].name.as_slice(), b"amount");
    assert_eq!(data.fields[0].doc.as_slice(), b"Price in stroops.");
    let Entry::UdtUnionV0(status) = read(&p, "status_type") else {
        panic!()
    };
    assert_eq!(status.name.as_slice(), b"::reference_schemas::Status");
    let Case::TupleV0(paid) = &status.cases[1] else {
        panic!()
    };
    award(&paid.type_[0]);
    let Entry::UdtErrorEnumV0(err) = read(&p, "failure_type") else {
        panic!()
    };
    assert_eq!(err.name.as_slice(), b"::reference_schemas::Rejection");
    assert_eq!(err.cases[0].value, 9);
    assert_eq!(err.cases[1].value, 3);
    let Entry::EventV0(event) = read(&p, "event_type") else {
        panic!()
    };
    assert_eq!(event.name.as_slice(), b"::reference_schemas::Settled");
    assert_eq!(event.prefix_topics[1].0.as_slice(), b"award");
    award(&event.params[1].type_);
}

#[test]
fn implicit_return_and_explicit_unit_differ_only_in_the_spec() {
    let p = Pair::new("schemas");
    for (call, getter, outputs) in [
        ("implicit", "no_output", &[][..]),
        ("explicit", "unit_output", &[Type::Void][..]),
        ("alias", "alias_output", &[Type::Void][..]),
    ] {
        p.returns(call, (), ());
        let Entry::FunctionV0(f) = read(&p, getter) else {
            panic!()
        };
        assert_eq!(f.name.0.as_slice(), call.as_bytes());
        assert_eq!(f.outputs.as_slice(), outputs);
    }
}
