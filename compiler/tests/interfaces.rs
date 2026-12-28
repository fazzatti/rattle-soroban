//! Cross-compile the callable interface into a typed Rattle adapter. Supply
//! an external directory of SDK contracts to extend this conformance corpus.
//! It measures signature and client interoperability, not business logic.
use quote::ToTokens;
use rattle_soroban::{client, compile, compile_unverified, interface, verifier::verify};
use std::{env, fmt::Write, fs, process::Command};
use stellar_xdr::{Limited, Limits, ReadXdr, ScSpecEntry, ScSpecFunctionV0};
use wasmparser::{Parser, Payload};

#[path = "support/case.rs"]
mod case;
#[path = "interfaces/qualified.rs"]
mod qualified;

fn signatures(wasm: &[u8]) -> Vec<ScSpecFunctionV0> {
    exported(wasm, false)
}

fn callbacks(wasm: &[u8]) -> Vec<ScSpecFunctionV0> {
    let mut result = vec![];
    for e in entries(wasm) {
        if let ScSpecEntry::FunctionV0(mut f) = e {
            if f.name.0.as_slice().starts_with(b"__") {
                f.doc = Default::default();
                for arg in f.inputs.iter_mut() {
                    arg.doc = Default::default();
                }
                result.push(f);
            }
        }
    }
    result.sort();
    result
}

fn events(wasm: &[u8]) -> Vec<stellar_xdr::ScSpecEventV0> {
    let mut result = vec![];
    for e in entries(wasm) {
        if let ScSpecEntry::EventV0(mut event) = e {
            event.doc = Default::default();
            event.lib = Default::default();
            for param in event.params.iter_mut() {
                param.doc = Default::default();
            }
            result.push(event);
        }
    }
    result.sort();
    result
}

fn entries(wasm: &[u8]) -> Vec<ScSpecEntry> {
    let mut entries = vec![];
    for section in Parser::new(0).parse_all(wasm) {
        let Payload::CustomSection(s) = section.unwrap() else {
            continue;
        };
        if s.name() != "contractspecv0" {
            continue;
        }
        let data = s.data();
        let mut r = Limited::new(std::io::Cursor::new(data), Limits::depth(64));
        while (r.inner.position() as usize) < data.len() {
            entries.push(ScSpecEntry::read_xdr(&mut r).unwrap());
        }
    }
    entries
}

fn exported(wasm: &[u8], include_constructor: bool) -> Vec<ScSpecFunctionV0> {
    let mut functions = vec![];
    for e in entries(wasm) {
        if let ScSpecEntry::FunctionV0(mut f) = e {
            let name = f.name.0.to_utf8_string().unwrap();
            if !name.starts_with("__") || (include_constructor && name == "__constructor") {
                f.doc = Default::default();
                for arg in f.inputs.iter_mut() {
                    arg.doc = Default::default();
                }
                functions.push(f);
            }
        }
    }
    functions.sort();
    functions.dedup();
    functions
}

// Function signatures name user types without spelling out their layouts.
// Remove descriptive metadata and sort *named cases* only. Preserve all
// field positions, discriminants and constituent types from the wire spec.
fn layouts(wasm: &[u8]) -> Vec<ScSpecEntry> {
    use stellar_xdr::ScSpecUdtUnionCaseV0;
    let mut layouts = vec![];
    for mut entry in entries(wasm) {
        match &mut entry {
            ScSpecEntry::UdtStructV0(t) => {
                t.doc = Default::default();
                t.lib = Default::default();
                for field in t.fields.iter_mut() {
                    field.doc = Default::default();
                }
            }
            ScSpecEntry::UdtEnumV0(t) => {
                t.doc = Default::default();
                t.lib = Default::default();
                for field in t.cases.iter_mut() {
                    field.doc = Default::default();
                }
                let mut cases = t.cases.to_vec();
                cases.sort();
                t.cases = cases.try_into().unwrap();
            }
            ScSpecEntry::UdtErrorEnumV0(t) => {
                t.doc = Default::default();
                t.lib = Default::default();
                for field in t.cases.iter_mut() {
                    field.doc = Default::default();
                }
                let mut cases = t.cases.to_vec();
                cases.sort();
                t.cases = cases.try_into().unwrap();
            }
            ScSpecEntry::UdtUnionV0(t) => {
                t.doc = Default::default();
                t.lib = Default::default();
                for field in t.cases.iter_mut() {
                    match field {
                        ScSpecUdtUnionCaseV0::VoidV0(v) => v.doc = Default::default(),
                        ScSpecUdtUnionCaseV0::TupleV0(v) => v.doc = Default::default(),
                    }
                }
                let mut cases = t.cases.to_vec();
                cases.sort();
                t.cases = cases.try_into().unwrap();
            }
            _ => continue,
        }
        layouts.push(entry);
    }
    layouts.sort();
    layouts.dedup();
    layouts
}

fn adapter(wasm: &[u8]) -> String {
    let mut source = client(wasm, "Upstream").unwrap();
    let file = syn::parse_file(&source).unwrap();
    source.push_str(
        r#"
#[instance] static Target: Address;
#[contract] pub fn __constructor(target: Address)
    modifies { Target }
    ensures { Target == target }
{ Target.set(target); }
"#,
    );
    for item in file.items {
        let syn::Item::Trait(t) = item else { continue };
        for member in t.items {
            let syn::TraitItem::Fn(f) = member else {
                panic!()
            };
            let mut args = vec!["Target.get()".to_owned()];
            for p in &f.sig.inputs {
                let syn::FnArg::Typed(p) = p else { panic!() };
                args.push(p.pat.to_token_stream().to_string());
            }
            let invoke = format!("Upstream::{}({})", f.sig.ident, args.join(", "));
            writeln!(source,"#[contract] pub {}\n    reads {{ Target }}\n    calls {{ {invoke} }}\n    ensures {{ result == response(0) }}\n{{ {invoke} }}",f.sig.to_token_stream()).unwrap();
        }
    }
    source
}

#[path = "support/bindings.rs"]
mod bindings;

fn verified_module(source: &str) -> Vec<u8> {
    if env::var_os("RATTLE_CLIENT_THEOREMS").is_some() {
        let c = case::Case::new();
        c.build(source, &["--verbose"], None);
        fs::read(c.out()).unwrap()
    } else {
        let a = compile(source, true).unwrap();
        verify(&a.wasm, &a.checks.unwrap().contracts, None).unwrap();
        a.wasm
    }
}

#[test]
fn client_round_trips_every_callable_argument_and_return_type() {
    let input = compile_unverified(include_str!("fixtures/builtins.rt"))
        .unwrap()
        .wasm;
    let adapter = compile(&adapter(&input), true).unwrap();
    verify(&adapter.wasm, &adapter.checks.unwrap().contracts, None).unwrap();
    assert_eq!(signatures(&input), signatures(&adapter.wasm));
    assert_eq!(layouts(&input), layouts(&adapter.wasm));
}

#[test]
fn sdk_contract_interfaces_compile_with_their_original_wire_signatures() {
    let mut contracts = vec![];
    if let Some(dir) = env::var_os("RATTLE_CLIENT_FIXTURES") {
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if path.extension().is_some_and(|e| e == "wasm") {
                contracts.push((
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    fs::read(path).unwrap(),
                ));
            }
        }
        contracts.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(!contracts.is_empty(), "no SDK modules found");
    } else {
        contracts.push((
            "invoice".into(),
            compile_unverified(include_str!("../../examples/invoice/invoice.rt"))
                .unwrap()
                .wasm,
        ));
    }
    let mut count = 0;
    let mut type_count = 0;
    let mut constructor_count = 0;
    let mut auth_count = 0;
    let mut event_count = 0;
    let mut dispatch = String::new();
    for (name, wasm) in &contracts {
        println!("Checking {name}");
        let schema = interface(wasm, "Reference").unwrap();
        let rebuilt = custom_spec(&schema.spec);
        assert_eq!(signatures(wasm), signatures(&rebuilt), "{name}");
        assert_eq!(layouts(wasm), layouts(&rebuilt), "{name}");
        assert_eq!(events(wasm), events(&rebuilt), "{name}");
        assert_eq!(callbacks(wasm), callbacks(&rebuilt), "{name}");
        event_count += events(&rebuilt).len();
        for callback in callbacks(&rebuilt) {
            match callback.name.0.as_slice() {
                b"__constructor" => constructor_count += 1,
                b"__check_auth" => auth_count += 1,
                _ => panic!("unexpected callback in {name}"),
            }
        }
        if let Some(source) = bindings::probe(&schema.source) {
            let module = verified_module(&source);
            assert_eq!(events(wasm), events(&module), "publisher for {name}");
            assert_eq!(callbacks(wasm), callbacks(&module), "callbacks for {name}");
            if let Some(dir) = env::var_os("RATTLE_BINDING_DIR") {
                fs::write(std::path::Path::new(&dir).join(name), module).unwrap();
            }
        }
        let bytes = verified_module(&adapter(wasm));
        let original = signatures(wasm);
        let types = layouts(wasm);
        type_count += types.len();
        assert_eq!(types, layouts(&bytes), "{name}");
        count += original.len();
        assert_eq!(original, signatures(&bytes), "{name}");
        for f in &original {
            writeln!(
                dispatch,
                "{}\t{}",
                name.trim_end_matches(".wasm"),
                f.name.0.to_utf8_string().unwrap()
            )
            .unwrap();
        }
        if let Some(dir) = env::var_os("RATTLE_ADAPTER_DIR") {
            fs::write(std::path::Path::new(&dir).join(name), &bytes).unwrap();
        }
    }
    if env::var_os("RATTLE_OPENZEPPELIN").is_some() {
        assert_eq!(contracts.len(), 60, "unexpected OpenZeppelin corpus");
        assert_eq!(count, 1005, "unexpected OpenZeppelin interface revision");
        assert_eq!(type_count, 272, "unexpected OpenZeppelin type layouts");
        assert_eq!(constructor_count, 50, "unexpected constructor surface");
        assert_eq!(auth_count, 3, "unexpected authorization callbacks");
        assert_eq!(event_count, 433, "unexpected event surface");
    }
    if let Some(file) = env::var_os("RATTLE_OZ_EXPECTED") {
        fs::write(file, dispatch).unwrap();
    }
    println!(
        "Verified {} modules, {count} callable signatures, {type_count} type layouts",
        contracts.len()
    );
    println!("Reconstructed {constructor_count} constructors, {auth_count} account callbacks and {event_count} event schemas");
}

#[test]
fn the_client_command_prints_the_selected_trait_name() {
    let c = case::Case::new();
    let wasm = compile_unverified(include_str!("../../examples/vault/vault.rt"))
        .unwrap()
        .wasm;
    fs::write(c.0.join("asset.wasm"), wasm).unwrap();
    let result = Command::new(case::CLI)
        .current_dir(&c.0)
        .args(["client", "asset.wasm", "--name", "ShareVault"])
        .output()
        .unwrap();
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(result.status.success());
    assert!(output.contains("trait ShareVault"));
    assert!(output.contains("fn preview_deposit(assets: i128) -> i128"));
    assert!(!output.contains("__constructor"));
}

fn custom_spec(data: &[u8]) -> Vec<u8> {
    let mut m = wasm_encoder::Module::new();
    m.section(&wasm_encoder::CustomSection {
        name: "contractspecv0".into(),
        data: data.into(),
    });
    m.finish()
}

fn entry(e: ScSpecEntry) -> Vec<u8> {
    use stellar_xdr::WriteXdr;
    custom_spec(&e.to_xdr(Limits::none()).unwrap())
}

#[test]
fn clients_reject_malformed_wasm() {
    assert!(client(b"bad", "Remote").is_err());
}

#[test]
fn plain_wasm_is_not_mistaken_for_a_contract() {
    let module = wasm_encoder::Module::new().finish();
    assert!(client(&module, "Remote")
        .unwrap_err()
        .contains("no Soroban contract specification"));
}

#[test]
fn truncated_metadata_cannot_generate_a_partial_interface() {
    let module = custom_spec(&[0, 0, 0, 0, 0, 1]);
    assert!(client(&module, "Remote")
        .unwrap_err()
        .contains("invalid contractspecv0"));
}

#[test]
fn invalid_identifier_encoding_is_rejected() {
    use stellar_xdr::ScSymbol;
    let f = ScSpecFunctionV0 {
        name: ScSymbol(vec![0xff].try_into().unwrap()),
        ..Default::default()
    };
    assert!(client(&entry(ScSpecEntry::FunctionV0(f)), "Remote").is_err());
}

#[test]
fn a_non_escapable_path_keyword_cannot_become_an_executable_method_name() {
    use stellar_xdr::ScSymbol;
    let f = ScSpecFunctionV0 {
        name: ScSymbol("self".try_into().unwrap()),
        ..Default::default()
    };
    let err = client(&entry(ScSpecEntry::FunctionV0(f)), "Remote").unwrap_err();
    assert!(err.contains("unsupported interface identifier"));
}

#[test]
fn a_foreign_user_type_cannot_shadow_the_local_address_type() {
    use stellar_xdr::ScSpecUdtStructV0;
    let t = ScSpecUdtStructV0 {
        name: "Address".try_into().unwrap(),
        ..Default::default()
    };
    let s = client(&entry(ScSpecEntry::UdtStructV0(t)), "Remote").unwrap();
    assert!(s.contains("struct RemoteAddress"));
}

#[test]
fn a_reserved_parameter_gets_a_safe_local_name() {
    use stellar_xdr::{ScSpecFunctionInputV0, ScSpecTypeDef, ScSymbol};
    let arg = ScSpecFunctionInputV0 {
        name: "result".try_into().unwrap(),
        type_: ScSpecTypeDef::Bool,
        ..Default::default()
    };
    let f = ScSpecFunctionV0 {
        name: ScSymbol("status".try_into().unwrap()),
        inputs: vec![arg].try_into().unwrap(),
        ..Default::default()
    };
    let s = client(&entry(ScSpecEntry::FunctionV0(f)), "Remote").unwrap();
    assert!(s.contains("fn status(arg_0: bool)"));
}

#[test]
fn a_one_element_tuple_does_not_collapse_to_a_scalar() {
    let source = "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn echo(v:(u32,))->(u32,){v}";
    let m = compile_unverified(source).unwrap();
    let s = client(&m.wasm, "Remote").unwrap();
    assert!(s.contains("fn echo(v: (u32,)) -> (u32,)"));
}

#[test]
fn client_generation_rejects_invalid_trait_names() {
    let m = compile_unverified(include_str!("fixtures/builtins.rt")).unwrap();
    assert!(client(&m.wasm, "enum").is_err());
}

#[test]
fn default_client_name_works_at_the_command_line() {
    let c = case::Case::new();
    let m = compile_unverified(include_str!("fixtures/builtins.rt")).unwrap();
    fs::write(c.0.join("f.wasm"), m.wasm).unwrap();
    let out = Command::new(case::CLI)
        .current_dir(&c.0)
        .args(["client", "f.wasm"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("trait Client"));
}

#[test]
fn the_vault_exports_the_full_reference_interface() {
    let source = include_str!("../../examples/vault/vault.rt");
    let m = compile_unverified(source).unwrap();
    let methods = signatures(&m.wasm);
    assert_eq!(methods.len(), 25);
    assert_eq!(exported(&m.wasm, true).len(), 26);
    if let Some(path) = env::var_os("RATTLE_VAULT_REFERENCE") {
        let original = fs::read(path).unwrap();
        assert_eq!(exported(&m.wasm, true), exported(&original, true));
        check_implementation(source, &original, &m.wasm);
    }
}

// Compare every upstream wire declaration, including error codes and
// event schemas. The collectible adds batch and royalty operations.
fn check_implementation(source: &str, original: &[u8], wasm: &[u8]) {
    let actual_events = events(wasm);
    for event in events(original) {
        assert!(
            actual_events.contains(&event),
            "missing or changed event {event:?}"
        );
    }
    let actual_types = layouts(wasm);
    for layout in layouts(original) {
        assert!(
            actual_types.contains(&layout),
            "missing or changed type {layout:?}"
        );
    }
    let schema = interface(original, "Required").unwrap();
    let (_, required) = schema.source.split_once("#[contractinterface]").unwrap();
    let checked = compile(&format!("{source}\n#[contractinterface]{required}"), true).unwrap();
    assert_eq!(wasm, checked.wasm);
    verify(&checked.wasm, &checked.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn identical_specs_from_linked_libraries_produce_one_declaration() {
    use stellar_xdr::{ScSymbol, WriteXdr};
    let f = ScSpecFunctionV0 {
        name: ScSymbol("price".try_into().unwrap()),
        ..Default::default()
    };
    let bytes = ScSpecEntry::FunctionV0(f).to_xdr(Limits::none()).unwrap();
    let s = client(&custom_spec(&bytes.repeat(2)), "Remote").unwrap();
    assert_eq!(s.matches("fn price(").count(), 1, "{s}");
}

#[test]
fn the_rwa_token_exports_the_full_reference_interface() {
    let source = include_str!("../../examples/rwa/rwa.rt");
    let m = compile_unverified(source).unwrap();
    let methods = signatures(&m.wasm);
    assert_eq!(methods.len(), 47);
    assert_eq!(exported(&m.wasm, true).len(), 48);
    if let Some(path) = env::var_os("RATTLE_RWA_REFERENCE") {
        let original = fs::read(path).unwrap();
        assert_eq!(exported(&m.wasm, true), exported(&original, true));
        check_implementation(source, &original, &m.wasm);
    }
}

#[test]
fn the_collection_includes_the_enumerable_and_burnable_reference_interface() {
    let source = include_str!("../../examples/collectible/collectible.rt");
    let m = compile_unverified(source).unwrap();
    let methods = exported(&m.wasm, true);
    assert_eq!(methods.len(), 24);
    if let Some(path) = env::var_os("RATTLE_NFT_REFERENCE") {
        let original = fs::read(path).unwrap();
        check_implementation(source, &original, &m.wasm);
        let required = exported(&original, true);
        assert_eq!(required.len(), 18);
        for method in required {
            assert!(methods.contains(&method), "{method:?}");
        }
    }
}

#[test]
fn the_interface_command_includes_the_constructor_and_event_schema() {
    let c = case::Case::new();
    let wasm = compile_unverified(include_str!("../../examples/vault/vault.rt"))
        .unwrap()
        .wasm;
    fs::write(c.0.join("vault.wasm"), wasm).unwrap();
    let result = Command::new(case::CLI)
        .current_dir(&c.0)
        .args(["interface", "vault.wasm"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("#[contractinterface]\ntrait Interface"));
    assert!(output.contains(
        "fn __constructor(name: String, symbol: String, asset: Address, decimals_offset: u32)"
    ));
    assert!(output.contains("#[contractevent(topics = [\"deposit\"], data_format = \"map\")]"));
    assert!(output.contains("#[topic] operator: Address,"));
}

#[test]
fn an_implemented_interface_emits_no_extra_guest_code() {
    let source = include_str!("../../examples/membership/membership.rt");
    let original = compile(source, true).unwrap();
    check_implementation(source, &original.wasm, &original.wasm);
}

#[test]
fn a_missing_callback_is_rejected_before_codegen_even_without_proofs() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contractinterface] trait Wallet {
    fn __check_auth(digest: BytesN<32>, signature: Bytes, contexts: Vec<Val>);
}
#[contract] pub fn balance() -> i128 reads {} {0}"#;
    let error = compile_unverified(source).err().unwrap();
    assert!(
        error.contains("missing public implementation of Wallet::__check_auth"),
        "{error}"
    );
}

#[test]
fn an_incompatible_command_line_parameter_is_rejected() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contractinterface] trait Quote {fn preview(assets:i128)->i128;}
#[contract] pub fn preview(amount:i128)->i128 ensures {result==amount} {amount}"#;
    let error = compile(source, true).err().unwrap();
    assert!(
        error.contains("Quote::preview requires the same argument names"),
        "{error}"
    );
}

#[test]
fn a_private_helper_cannot_satisfy_a_public_interface() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contractinterface] trait Quote {fn amount()->u32;}
fn amount()->u32 {42}
#[contract] pub fn expose()->u32 ensures {result==42} {amount()}"#;
    let error = compile_unverified(source).err().unwrap();
    assert!(
        error.contains("missing public implementation of Quote::amount"),
        "{error}"
    );
}

#[test]
fn a_client_cannot_invoke_a_host_only_callback() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contractclient] trait Wallet {fn __constructor();}
#[contract] pub fn value() reads {} {}"#;
    let error = compile_unverified(source).err().unwrap();
    assert!(
        error.contains("reserved contract entry __constructor"),
        "{error}"
    );
}

#[test]
fn interface_inheritance_cannot_silently_omit_requirements() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contractinterface] trait Quote: Token {fn preview();}
#[contract] pub fn preview() reads {} {}"#;
    let error = compile_unverified(source).err().unwrap();
    assert!(error.contains("without inheritance"), "{error}");
}

#[test]
fn interface_generation_preserves_the_vector_event_format_and_field_order() {
    let original = compile_unverified(
        r#"#![dialect(Rust)]
#![soroban]
#[contractevent(topics=["asset","changed"], data_format="vec")]
struct Change { amount:i128, #[topic] owner:Address, fee:i128 }
#[contract] pub fn counter()->u32 reads {} {1}"#,
    )
    .unwrap();
    let schema = interface(&original.wasm, "Api").unwrap();
    assert!(schema.source.contains("data_format = \"vec\""));
    assert_eq!(events(&original.wasm), events(&custom_spec(&schema.spec)));
}

#[test]
fn the_full_type_catalog_round_trips_as_an_implementation_interface() {
    let original = compile_unverified(include_str!("fixtures/builtins.rt")).unwrap();
    let schema = interface(&original.wasm, "NativeTypes").unwrap();
    let rebuilt = custom_spec(&schema.spec);
    assert_eq!(layouts(&original.wasm), layouts(&rebuilt));
    assert_eq!(events(&original.wasm), events(&rebuilt));
    assert_eq!(signatures(&original.wasm), signatures(&rebuilt));
}

#[test]
fn user_defined_types_in_the_implementation_cannot_be_silently_renamed() {
    let t = stellar_xdr::ScSpecUdtStructV0 {
        name: "Address".try_into().unwrap(),
        ..Default::default()
    };
    let problem = interface(&entry(ScSpecEntry::UdtStructV0(t)), "Api")
        .err()
        .unwrap();
    assert!(
        problem.contains("cannot preserve interface type Address"),
        "{problem}"
    );
}

#[test]
fn a_third_static_event_topic_cannot_be_encoded_in_stellar_xdr() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contractevent(topics=["a","b","c"])] struct Paid { value:i128 }
#[contract] pub fn price()->u32 reads {} {1}"#;
    let error = compile_unverified(source).err().unwrap();
    assert!(error.contains("at most two prefix topics"), "{error}");
}

#[test]
fn the_account_interface_requires_both_host_callbacks() {
    let source = include_str!("fixtures/account.rt");
    let original = compile(source, true).unwrap();
    let schema = interface(&original.wasm, "Account").unwrap();
    let rebuilt = custom_spec(&schema.spec);
    assert_eq!(callbacks(&original.wasm).len(), 2);
    assert_eq!(callbacks(&original.wasm), callbacks(&rebuilt));
    check_implementation(source, &original.wasm, &original.wasm);
}

#[test]
fn a_non_utf8_event_topic_fails_without_partial_cli_output() {
    use stellar_xdr::{ScSpecEventV0, ScSymbol};
    let event = ScSpecEventV0 {
        name: "Changed".try_into().unwrap(),
        prefix_topics: vec![ScSymbol(vec![0xff].try_into().unwrap())]
            .try_into()
            .unwrap(),
        ..Default::default()
    };
    let c = case::Case::new();
    fs::write(c.0.join("broken.wasm"), entry(ScSpecEntry::EventV0(event))).unwrap();
    let report = Command::new(case::CLI)
        .current_dir(&c.0)
        .args(["interface", "broken.wasm"])
        .output()
        .unwrap();
    assert!(!report.status.success());
    assert!(report.stdout.is_empty());
    assert!(String::from_utf8(report.stderr)
        .unwrap()
        .contains("No interface written."));
}

#[test]
fn an_invalid_prefix_cannot_escape_an_event_declaration() {
    use stellar_xdr::{ScSpecEventV0, ScSymbol};
    let event = ScSpecEventV0 {
        name: "Changed".try_into().unwrap(),
        prefix_topics: vec![ScSymbol("bad-topic".try_into().unwrap())]
            .try_into()
            .unwrap(),
        ..Default::default()
    };
    let error = interface(&entry(ScSpecEntry::EventV0(event)), "Imported")
        .err()
        .unwrap();
    assert!(error.contains("invalid Symbol"), "{error}");
}

#[test]
fn invalid_event_names_fail_before_writing_source() {
    let event = stellar_xdr::ScSpecEventV0 {
        name: "crate".try_into().unwrap(),
        ..Default::default()
    };
    let error = interface(&entry(ScSpecEntry::EventV0(event)), "Imported")
        .err()
        .unwrap();
    assert!(
        error.contains("unsupported interface identifier"),
        "{error}"
    );
}

#[test]
fn event_field_names_are_checked_even_for_unused_events() {
    use stellar_xdr::{ScSpecEventParamV0, ScSpecEventV0};
    let event = ScSpecEventV0 {
        name: "Transfer".try_into().unwrap(),
        params: vec![ScSpecEventParamV0 {
            name: "super".try_into().unwrap(),
            ..Default::default()
        }]
        .try_into()
        .unwrap(),
        ..Default::default()
    };
    let error = interface(&entry(ScSpecEntry::EventV0(event)), "Imported")
        .err()
        .unwrap();
    assert!(
        error.contains("unsupported interface identifier"),
        "{error}"
    );
}

#[test]
fn missing_client_path_reports_usage() {
    let result = Command::new(case::CLI).arg("client").output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("client <file.wasm>"));
}

#[test]
fn client_generation_from_an_empty_module_is_a_clean_cli_error() {
    let c = case::Case::new();
    fs::write(c.0.join("empty.wasm"), wasm_encoder::Module::new().finish()).unwrap();
    let result = Command::new(case::CLI)
        .current_dir(&c.0)
        .args(["client", "empty.wasm"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("no Soroban contract specification"));
}
