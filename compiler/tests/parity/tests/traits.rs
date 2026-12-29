use crate::Pair;

#[test]
fn impl_helpers_call_reserve_and_match_its_concrete_argument_and_schema() {
    use soroban_sdk::xdr::{Limits, ReadXdr, ScSpecEntry, ScSpecTypeDef, ScVal};
    let p = Pair::new("traits");
    // Both ledgers need an independent code entry for the destination.
    // Otherwise only the Rust ledger reuses its caller's code hash.
    // Append an empty custom section named "companion" (9-byte name,
    // 10-byte payload), leaving every executable section unchanged.
    let mut code = std::fs::read(super::artifacts().join("rust/reference_traits.wasm")).unwrap();
    code.extend_from_slice(b"\0\x0a\x09companion");
    let contract = p.env().register(code.as_slice(), ());
    assert_eq!(contract, p.rattle.env.register(code.as_slice(), ()));
    super::compare_state(p.rattle.state(), p.rust.state());
    for n in [0u32, 100, 101, u32::MAX] {
        let ScVal::Vec(Some(packet)) = p.compare("order", (&contract, n)).unwrap() else {
            panic!("expected a response, argument tuple and raw schema");
        };
        let [ScVal::U32(reserved), ScVal::Vec(Some(args)), ScVal::Bytes(bytes)] = packet.as_slice()
        else {
            panic!("invalid order packet");
        };
        assert_eq!(*reserved, n.min(100));
        assert_eq!(args.as_slice(), &[ScVal::U32(n)]);
        let ScSpecEntry::FunctionV0(f) =
            ScSpecEntry::from_xdr(bytes.0.as_slice(), Limits::none()).unwrap()
        else {
            panic!("expected a raw function spec");
        };
        assert_eq!(f.name.0.as_slice(), b"reserve");
        assert_eq!(f.inputs.len(), 1);
        assert_eq!(f.inputs[0].name.as_slice(), b"amount");
        assert_eq!(f.inputs[0].type_, ScSpecTypeDef::U32);
        assert_eq!(f.outputs.as_slice(), &[ScSpecTypeDef::U32]);
    }
}

#[test]
fn sdk_exports_overrides_and_selected_defaults() {
    let p = Pair::new("traits");
    p.returns("quota", (), 32u32);
    p.returns("reset_after", (), 20u32);
    for n in [0u32, 1, 31, 32, 33, 99, 100, 101, u32::MAX] {
        p.returns("available", (n,), 32u32.saturating_sub(n));
        p.returns("reserve", (n,), n.min(100));
    }
}

#[test]
fn interface_helpers_keep_their_own_docs_and_callback_schemas() {
    use soroban_sdk::xdr::{Limits, ReadXdr, ScSpecEntry, ScSpecTypeDef, ScVal};
    use soroban_sdk::{vec, IntoVal, Val, Vec};
    let p = Pair::new("traits");
    for (entry, name, doc, arg, output) in [
        (
            "available_schema",
            "available",
            "Available units after earlier orders.",
            "used",
            true,
        ),
        (
            "reserve_schema",
            "reserve",
            "Current policy limit.",
            "requested",
            true,
        ),
        (
            "setup_schema",
            "__constructor",
            "Set the initial quota.",
            "limit",
            false,
        ),
    ] {
        let ScVal::Bytes(bytes) = p.compare(entry, ()).unwrap() else {
            panic!("missing {name} spec");
        };
        let ScSpecEntry::FunctionV0(f) =
            ScSpecEntry::from_xdr(bytes.0.as_slice(), Limits::none()).unwrap()
        else {
            panic!("expected function");
        };
        assert_eq!(f.name.0.as_slice(), name.as_bytes());
        assert_eq!(f.doc.as_slice(), doc.as_bytes());
        assert_eq!(f.inputs.len(), 1);
        assert_eq!(f.inputs[0].name.as_slice(), arg.as_bytes());
        assert_eq!(f.inputs[0].type_, ScSpecTypeDef::U32);
        assert_eq!(f.outputs.len(), usize::from(output));
    }
    for n in [0u32, 7, u32::MAX] {
        let args: Vec<Val> = vec![p.env(), n.into_val(p.env())];
        p.returns("setup", (n,), (args.clone(), args));
    }
}
