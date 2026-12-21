//! The editor uses the same parser and type checker as contract builds.
use rattle_soroban::check_source;

#[test]
fn checks_sdk_methods_and_storage_without_the_provers() {
    check_source(include_str!("../../examples/verified-counter/counter.rt")).unwrap();
}

#[test]
fn checking_is_not_a_proof_of_a_postcondition() {
    check_source(include_str!(
        "../../examples/verification-failures/wrong-increment.rt"
    ))
    .unwrap();
}

#[test]
fn a_type_error_identifies_the_expression_line() {
    let source = "#![no_std]\n#[contract] pub fn id() -> u32 {\n    true\n}";
    let err = check_source(source).unwrap_err();
    assert!(err.contains("line 3: expected U32, got Bool"), "{err}");
}

#[test]
fn accepts_an_unannotated_numeric_method() {
    check_source("#![dialect(Rust)] #[contract] pub fn value() -> u32 { 1 }").unwrap();
}

#[test]
fn checks_the_names_in_a_numeric_specification() {
    let source =
        "#![dialect(Rust)] #[total] pub fn value(x: u32) -> u32 ensures { result ≡ x } { x }";
    check_source(source).unwrap();
    assert!(check_source(&source.replace("≡ x", "≡ unknown"))
        .unwrap_err()
        .contains("unknown"));
}

#[test]
fn compact_parse_error_retains_its_location() {
    let err = check_source("#![dialect(Rust)]\n#[contract] pub fn 12() {}").unwrap_err();
    assert!(err.starts_with("Line 2, column "), "{err}");
}

#[test]
fn editor_metadata_describes_the_storage_schema_resolved_by_the_front_end() {
    let info =
        rattle_soroban::analyze_source(include_str!("../../examples/invoice/invoice.rt")).unwrap();
    let invoices = &info.storage["Invoices"];
    assert_eq!(invoices.domain, "persistent");
    assert_eq!(invoices.keys, ["u64"]);
    assert_eq!(invoices.value, "Invoice");
    assert_eq!(info.storage["Merchant"].domain, "instance");
    assert_eq!(info.storage["Merchant"].value, "Address");
}

#[test]
fn editor_metadata_preserves_the_response_type_in_a_calls_clause() {
    let info = rattle_soroban::analyze_source(include_str!("fixtures/fallible_client.rt")).unwrap();
    assert_eq!(info.responses["direct"], ["Result<u64, QuoteError>"]);
    assert_eq!(info.responses["forward"], ["Result<u64, Error>"]);
}

#[test]
fn editor_metadata_preserves_legacy_table_value_and_key_types() {
    let info = rattle_soroban::analyze_source(include_str!("fixtures/asset.rt")).unwrap();
    assert_eq!(info.storage["Votes"].value, "i128");
    assert_eq!(info.storage["Votes"].keys, ["(Address, u32)"]);
}

#[test]
fn ambiguous_wire_names_do_not_expose_an_arbitrary_domain_in_the_editor() {
    let info = rattle_soroban::analyze_source(
        r#"#![dialect(Rust)]
        #![soroban]
        const K: Symbol = symbol_short!("Tag");
        #[contract] pub struct C;
        #[contractimpl] impl C {
            pub fn set(e: Env, n: u32) {
                e.storage().persistent().set(&K, &n);
                e.storage().temporary().set(&K, &n);
            }
        }"#,
    )
    .unwrap();
    assert!(!info.storage.contains_key("Tag"));
}

#[test]
fn editor_metadata_formats_generic_and_parameterized_storage_types() {
    let info = rattle_soroban::analyze_source(
        r#"#![dialect(Rust)]
        #![soroban]
        #[temporary] static Cache: Map<Address, Vec<BytesN<32>>>;
        #[persistent] static Owner: Option<Address>;
        #[persistent] static Point: Bls12381G1Affine;
        #[contract] pub fn ping() -> u32 { 1 }"#,
    )
    .unwrap();
    assert_eq!(info.storage["Cache"].domain, "temporary");
    assert_eq!(info.storage["Cache"].value, "Map<Address, Vec<BytesN<32>>>");
    assert_eq!(info.storage["Owner"].value, "Option<Address>");
    assert_eq!(info.storage["Point"].value, "Bls12381G1Affine");
}

#[test]
fn editor_metadata_distinguishes_executable_reference_storage() {
    let info = rattle_soroban::analyze_source(include_str!("fixtures/sdk_releases.rt")).unwrap();
    let slot = info
        .storage
        .values()
        .find(|s| s.domain == "executable_refs")
        .unwrap();
    assert_eq!(slot.value, "BytesN<32>");
}

#[test]
fn void_external_calls_have_a_unit_return_type() {
    let info =
        rattle_soroban::analyze_source(include_str!("../../examples/invoice/invoice.rt")).unwrap();
    assert!(info.responses.values().flatten().any(|ty| ty == "()"));
}

#[test]
fn dynamic_keys_do_not_introduce_storage_aliases() {
    let info = rattle_soroban::analyze_source(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub struct C;
        #[contractimpl] impl C {
            pub fn save(env: Env, k: Address, v: u32) { env.storage().temporary().set(&k, &v); }
        }"#,
    )
    .unwrap();
    assert!(info.storage.is_empty());
}

#[test]
fn numeric_events_and_authorization_are_available_to_editor_queries() {
    let info = rattle_soroban::analyze_source(include_str!("fixtures/legacy/counter.rt")).unwrap();
    assert!(info.numeric_events.contains("Increment"));
    assert_eq!(info.storage["count"].value, "u32");
    assert_eq!(info.storage["owner"].value, "Address");
}

#[test]
fn editor_host_names_and_argument_types_come_from_the_live_compiler_catalog() {
    let functions: std::collections::BTreeMap<_, _> = rattle_soroban::host_functions()
        .map(|f| (f.name, f))
        .collect();
    let sequence = &functions["get_ledger_sequence"];
    assert!(sequence.parameters.is_empty());
    assert_eq!(sequence.output, "u32");
    let key = &functions["map_key_by_pos"];
    assert_eq!(
        key.parameters,
        [("m", "Map<Val, Val>".into()), ("i", "u32".into())]
    );
    assert!(key.documentation.contains("map"));
    assert!(!functions.contains_key("dummy0"));
    assert!(functions.values().all(|f| !f.output.is_empty()));
}
