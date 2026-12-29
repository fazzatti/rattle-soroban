use super::{client, custom_spec, entries, interface};
use stellar_xdr::{self as xdr, ScSpecTypeDef as D};

#[path = "market.rs"]
mod fixture;
use fixture::{market, record, rejected, udt, wasm};

#[test]
fn all_nested_references_follow_path_order_across_sections() {
    let mut spec = market();
    let original = wasm(&spec);
    let local = interface(&original, "Trader").unwrap();
    let remote = client(&original, "Desk").unwrap();
    for source in [&local.source, &remote] {
        for text in [
            r#"// SDK path "ask::Quote" -> "Quote""#,
            r#"// SDK collision "::bid::Quote" -> "Quote3""#,
            "struct Quote {\n    ask: i128,",
            "struct Quote2 {\n    unit: Mode,",
            "struct Quote3 {\n    bid: u32,",
            "Filled(Quote3, Quote2)",
            "fn quote(prices: Option<Vec<Map<Mode, (Quote, Quote3)>>>) -> Result<Report, Reason>",
            "Expired = 19",
        ] {
            assert!(source.contains(text), "{text}\n{source}");
        }
    }
    assert!(local.source.contains("struct Quote4 {\n    price: Quote3,"));
    assert!(!remote.contains("struct Quote4"));
    spec.reverse();
    assert_eq!(local.spec, interface(&wasm(&spec), "Trader").unwrap().spec);
    let roundtrip = custom_spec(&local.spec);
    assert_eq!(entries(&roundtrip).len(), spec.len());
    assert_eq!(local.spec, interface(&roundtrip, "Trader").unwrap().spec);
}

#[test]
fn reencoding_retains_non_alphabetical_abi_variant_order() {
    use xdr::{ScSpecEntry as E, ScSpecUdtUnionCaseV0 as Case};
    let local = interface(&wasm(&market()), "Trader").unwrap();
    let mut kinds = 0;
    for entry in entries(&custom_spec(&local.spec)) {
        match entry {
            E::UdtEnumV0(e) => {
                assert_eq!(e.cases[0].name.as_slice(), b"Limit");
                assert_eq!(e.cases[1].name.as_slice(), b"Auction");
            }
            E::UdtErrorEnumV0(e) => {
                assert_eq!(e.cases[0].name.as_slice(), b"Expired");
                assert_eq!(e.cases[1].name.as_slice(), b"BadOffer");
            }
            E::UdtUnionV0(e) => {
                assert!(matches!(&e.cases[0], Case::VoidV0(v) if v.name.as_slice()==b"Pending"));
                assert!(matches!(&e.cases[1], Case::TupleV0(v) if v.name.as_slice()==b"Filled"));
            }
            _ => continue,
        }
        kinds += 1;
    }
    assert_eq!(kinds, 3);
}

#[test]
fn simple_names_and_reserved_sdk_items_claim_names_before_numbering() {
    let old = record("Quote", "amount", D::U32);
    let spec = vec![
        record("::book::Quote", "amount", udt("::Quote")),
        record("::book::Client", "owner", D::Address),
        record("Request", "client", udt("book::Client")),
        record("Client2", "id", D::I32),
        record("::remote::Address", "account", D::Address),
        old.clone(),
        old,
    ];
    let source = interface(&wasm(&spec), "Exchange").unwrap().source;
    for text in [
        "struct Quote2 {\n    amount: Quote,",
        "struct Client3 {\n    owner: Address,",
        "client: Client3,",
        "struct Address2 {\n    account: Address,",
    ] {
        assert!(source.contains(text), "{text}\n{source}");
    }
    assert_eq!(source.matches("struct Quote {").count(), 1);
}

#[test]
fn path_text_is_never_source_syntax_and_the_final_name_is_checked() {
    let mut doc = record("x\nfn fake() {}::Quote", "units", D::U32);
    let output = client(&wasm(&[doc.clone()]), "Desk").unwrap();
    assert!(output.contains(r#"// SDK path "x\nfn fake() {}::Quote" -> "Quote""#));
    assert!(!output.contains("\nfn fake"));
    let xdr::ScSpecEntry::UdtStructV0(definition) = &mut doc else {
        unreachable!()
    };
    definition.name = b"\xff::Receipt".to_vec().try_into().unwrap();
    assert!(client(&wasm(&[doc]), "Desk")
        .unwrap()
        .contains("struct Receipt"));
    assert!(client(
        &wasm(&[record("::book::not-valid", "amount", D::I64)]),
        "Desk"
    )
    .is_err());
}

#[test]
fn a_missing_or_ambiguous_path_never_falls_back_to_a_matching_stem() {
    for (spec, why) in rejected() {
        let input = wasm(&spec);
        let err = client(&input, "Desk").unwrap_err();
        assert!(err.contains(why), "{err}");
        assert_eq!(interface(&input, "Api").err().unwrap(), err);
    }
}
