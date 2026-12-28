use crate::{contract, error, model};
use rattle_soroban::{client, compile_unverified, interface, SDK_COMPATIBILITY_VERSION};
use stellar_xdr::{Limited, Limits, ReadXdr, ScMetaEntry};
use wasmparser::{Parser, Payload};

fn section<'a>(wasm: &'a [u8], name: &str) -> &'a [u8] {
    let mut sections = Parser::new(0)
        .parse_all(wasm)
        .filter_map(|v| match v.unwrap() {
            Payload::CustomSection(s) if s.name() == name => Some(s.data()),
            _ => None,
        });
    let data = sections.next().unwrap();
    assert!(sections.next().is_none(), "duplicate {name} section");
    data
}

fn assert_metadata(wasm: &[u8], user: &[(&str, &str)]) {
    let mut bytes = Limited::new(section(wasm, "contractmetav0"), Limits::none());
    let versions = [
        ("rattlever", env!("CARGO_PKG_VERSION")),
        ("sdkcompat", SDK_COMPATIBILITY_VERSION),
    ];
    for (key, value) in versions.iter().chain(user) {
        let ScMetaEntry::ScMetaV0(m) = ScMetaEntry::read_xdr(&mut bytes).unwrap();
        assert_eq!(m.key.as_slice(), key.as_bytes());
        assert_eq!(m.val.as_slice(), value.as_bytes());
    }
    assert!(bytes.inner.is_empty(), "unexpected extra metadata");
    assert_eq!(
        section(wasm, "contractenvmetav0"),
        soroban_env_common::meta::XDR.as_slice()
    );
}

#[test]
fn sep41_keeps_the_pinned_sdk_version_and_all_public_docs_in_verified_wasm() {
    use rattle_soroban::{compile, inspect_sdk_wasm, verifier::verify};
    use stellar_xdr::ScSpecEntry;

    let host: toml::Table = toml::from_str(include_str!("../host/Cargo.toml")).unwrap();
    let token: toml::Table =
        toml::from_str(include_str!("../../../examples/sep41/rust/Cargo.toml")).unwrap();
    let pin = format!("={SDK_COMPATIBILITY_VERSION}");
    for deps in [&host["workspace"]["dependencies"], &token["dependencies"]] {
        assert_eq!(deps["soroban-sdk"].as_str(), Some(pin.as_str()));
    }
    let source = include_str!("../../../examples/sep41/token.rt");
    let compiled = compile(source, true).unwrap();
    assert_metadata(
        &compiled.wasm,
        &[(
            "description",
            "Fixed issuance for SEP-41 Testnet comparisons.",
        )],
    );
    let mut counts = (0, 0, 0);
    for entry in inspect_sdk_wasm(&compiled.wasm).unwrap().specification {
        match entry {
            ScSpecEntry::FunctionV0(f) if !f.doc.is_empty() => counts.0 += 1,
            ScSpecEntry::EventV0(e) if !e.doc.is_empty() => counts.1 += 1,
            ScSpecEntry::UdtErrorEnumV0(e) if e.cases.iter().all(|c| !c.doc.is_empty()) => {
                counts.2 += e.cases.len();
            }
            _ => panic!("undocumented or unexpected SEP-41 export"),
        }
    }
    assert_eq!(counts, (11, 5, 15));
    verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn literal_metadata_has_the_sdk_wire_shape() {
    let description = r#"contractmeta!(val="Test 🪐",key="description");"#;
    let author = r#"contractmeta!(key="author",val="team");"#;
    let compile = |meta: &str| {
        compile_unverified(&contract(&format!(
            "{meta}\n#[contractimpl] impl Test {{pub fn get()->u32 {{42}}}}"
        )))
        .unwrap()
        .wasm
    };
    let wasm = compile(&format!("{description}{author}"));
    assert_eq!(wasm, compile(&format!("{author}{description}")));
    assert_metadata(&wasm, &[("author", "team"), ("description", "Test 🪐")]);
    assert_eq!(
        section(&wasm, "contractspecv0"),
        section(&compile(""), "contractspecv0")
    );
}

#[test]
fn direct_builds_record_versions_without_an_explicit_macro_and_bind_them_to_replay() {
    use rattle_soroban::{compile, inspect_sdk_wasm, verifier::verify};
    use stellar_xdr::ScSpecEntry;
    let source = contract(
        "#[contractimpl] impl Test {
             /// Return the original amount.
             pub fn amount(n:u32)->u32 ensures {result == n} {n}
         }",
    );
    let compiled = compile(&source, true).unwrap();
    let mut wasm = compiled.wasm;
    assert_eq!(wasm, compile_unverified(&source).unwrap().wasm);
    assert_metadata(&wasm, &[]);
    let spec = inspect_sdk_wasm(&wasm).unwrap().specification;
    let ScSpecEntry::FunctionV0(f) = spec.first().unwrap() else {
        panic!("expected a function specification");
    };
    assert_eq!(f.doc.as_slice(), b"Return the original amount.");
    let contracts = compiled.checks.unwrap().contracts;
    verify(&wasm, &contracts, None).unwrap();
    let version = SDK_COMPATIBILITY_VERSION.as_bytes();
    let at = wasm
        .windows(version.len())
        .position(|v| v == version)
        .unwrap();
    wasm[at] ^= 1;
    let reason = verify(&wasm, &contracts, None).unwrap_err().to_string();
    assert!(
        reason.contains("differs from the canonical module"),
        "{reason}"
    );

    let direct = "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn get()->u32 {42}";
    assert_metadata(&compile_unverified(direct).unwrap().wasm, &[]);
}

#[test]
fn explicit_metadata_cannot_claim_the_direct_compilers_version_keys() {
    for (key, value) in [
        ("rattlever", env!("CARGO_PKG_VERSION")),
        ("sdkcompat", "0.0.0"),
    ] {
        let body = format!(
            r#"contractmeta!(key="{key}", val="{value}");
               #[contractimpl] impl Test {{pub fn get()->u32 {{42}}}}"#
        );
        let diagnostic = format!("contract metadata key {key:?} is reserved");
        assert!(error(&body).contains(&diagnostic));
        assert!(rattle_soroban::check_source(&contract(&body))
            .unwrap_err()
            .contains(&diagnostic));
    }
}

#[test]
fn metadata_expands_sdk_values_without_reading_files_or_environment() {
    let src = contract(
        r#"contractmeta!(key="wire", val=concat!(
        stringify!(Receipt), '-', concat!("v", 0x10u32), "/", 3.25f32, true, "🪐",
    ));
    #[contractimpl] impl Test {pub fn get()->u32 {42}}"#,
    );
    let simple = contract(
        r#"contractmeta!(key="wire", val="Receipt-v16/3.25true🪐");
    #[contractimpl] impl Test {pub fn get()->u32 {42}}"#,
    );
    assert_eq!(
        compile_unverified(&src).unwrap().wasm,
        compile_unverified(&simple).unwrap().wasm
    );
    for bad in [
        r#"key=concat!("k"),val="x""#,
        r#"key="x",val=true"#,
        r#"key="x",val=concat!(include_str!("never"))"#,
        r#"key="x",val=concat!(env!("never"))"#,
        r#"key="x",val=concat!(b'x')"#,
        r#"key="x",val=concat!("oops" "missing comma")"#,
        r#"key="x",val=concat!(1usize)"#,
        r#"key="x",val=concat!(some_value)"#,
    ] {
        assert!(
            error(&format!("contractmeta!({bad});")).contains("literal strings"),
            "{bad}"
        );
    }
}

#[test]
fn metadata_requires_both_fields() {
    assert!(error(r#"contractmeta!(key="asset");"#).contains("both key and val"));
}

#[test]
fn metadata_rejects_duplicate_keys() {
    assert!(
        error(r#"contractmeta!(key="asset",val="a");contractmeta!(key="asset",val="b");"#)
            .contains("duplicate contract metadata")
    );
}

#[test]
fn metadata_rejects_misspelled_parameters() {
    assert!(error(r#"contractmeta!(key="asset",value="a");"#).contains("use contractmeta!"));
}

#[test]
fn metadata_never_expands_an_arbitrary_macro() {
    assert!(error(r#"contractmeta!(key="asset",val=env!("ASSET"));"#).contains("literal strings"));
}

#[test]
fn aliases_resolve_even_in_nested_types() {
    let s = "pub type Amount=Units; type Units=i128; type List=Vec<Amount>;
        #[contractimpl] impl Test {pub fn first(xs:List)->Option<Amount> reads {} {xs.get(0)}}";
    assert!(model(s).contains("first"));
}

#[test]
fn recursive_aliases_are_rejected_before_expansion_exhausts_the_stack() {
    assert!(error("type A=B; type B=Vec<A>;").contains("recursive"));
}

#[test]
fn generic_aliases_require_a_concrete_specialization() {
    assert!(error("type Entry<T>=Vec<T>; type Bad=Entry;").contains("concrete"));
}

#[test]
fn unknown_alias_targets_are_rejected_even_if_unused() {
    assert!(error("type C=NoSuch;").contains("unknown Soroban type"));
}

#[test]
fn contract_error_and_host_error_have_distinct_wire_types() {
    let source = contract(
        r#"#[contracterror] enum Error { Bad = 8 }
        #[contractimpl] impl Test {
            pub fn read(e: soroban_sdk::Error) -> Result<u32,Error> { Ok(1) }
        }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    let api = interface(&wasm, "Journal").unwrap().source;
    assert!(api.contains("enum Error"));
    assert!(api.contains("fn read(e: soroban_sdk::Error) -> Result<u32, Error>"));
    let remote = client(&wasm, "Remote").unwrap();
    assert!(remote.contains("enum RemoteError"));
    assert!(remote.contains("fn read(e: Error) -> Result<u32, RemoteError>"));
}

#[test]
fn empty_sdk_records_are_rejected_but_empty_events_and_contracts_are_valid() {
    for fields in ["{}", "();", ";"] {
        let reason = error(&format!(
            "#[contracttype] struct Marker{fields}
             #[contractimpl] impl Test {{ pub fn notify() {{}} }}"
        ));
        assert!(reason.contains("must have at least one field"), "{reason}");
    }
    model(
        "#[contractevent] struct Ping; #[contractevent] struct Tick {}
           #[contractimpl] impl Test { pub fn check() reads {} {} }",
    );
}

#[test]
fn raw_keyword_methods_and_fields_match_their_sdk_wire_spelling() {
    use rattle_soroban::{compile, inspect_sdk_wasm, verifier::verify};
    use stellar_xdr::ScSpecEntry;
    let module = compile(include_str!("../parity/keywords/contract.rt"), true).unwrap();
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
    let info = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(info.functions["match"], 2);
    assert_eq!(info.functions["move"], 1);
    assert_eq!(info.specification.len(), 3);
    for entry in &info.specification {
        match entry {
            ScSpecEntry::FunctionV0(f) if f.name.0.as_slice() == b"match" => {
                assert_eq!(f.inputs[0].name.as_slice(), b"type");
            }
            ScSpecEntry::FunctionV0(f) => assert_eq!(f.name.0.as_slice(), b"move"),
            ScSpecEntry::UdtStructV0(s) => {
                assert_eq!(s.fields[0].name.as_slice(), b"size");
                assert_eq!(s.fields[1].name.as_slice(), b"type");
            }
            _ => panic!("unexpected entry {entry:?}"),
        }
    }
    let remote = client(&module.wasm, "Remote").unwrap();
    let schema = interface(&module.wasm, "Exchange").unwrap();
    for text in [&remote, &schema.source] {
        assert!(
            text.contains("fn r#match(r#type: u32, size: u32) -> Quote;"),
            "{text}"
        );
        assert!(text.contains("fn r#move(quote: Quote) -> u32;"), "{text}");
        assert!(text.contains("r#type: u32,"), "{text}");
        syn::parse_file(text).unwrap();
    }
    let (_, required) = schema.source.split_once("#[contractinterface]").unwrap();
    let paired = include_str!("../parity/keywords/contract.rt");
    let checked = compile_unverified(&format!("{paired}\n#[contractinterface]{required}")).unwrap();
    assert_eq!(module.wasm, checked.wasm);
    let proxy = format!(
        "{remote}\n#[contract] pub fn r#match(a:Address, r#type:u32, size:u32)->Quote {{
            Remote::r#match(a,r#type,size)
        }}"
    );
    let proxy = compile_unverified(&proxy).unwrap();
    assert_eq!(inspect_sdk_wasm(&proxy.wasm).unwrap().functions["match"], 3);
}

#[test]
fn raw_keyword_user_types_variants_and_event_fields_are_escaped_on_import() {
    let body = r#"#[contracttype] pub struct r#type { pub r#mod: u32 }
        #[contracttype] pub enum r#enum { r#match(r#type), r#loop }
        #[contractevent] pub struct r#struct { #[topic] pub r#ref: u32, pub r#move: u32 }
        #[contractimpl] impl Test {
            pub fn r#for(x:r#type) -> r#enum { r#enum::r#match(x) }
            pub fn send(e:Env, x:r#type) {
                r#struct { r#ref: x.r#mod, r#move: 1 }.publish(&e);
            }
        }"#;
    let wasm = compile_unverified(&contract(body)).unwrap().wasm;
    let api = interface(&wasm, "Board").unwrap().source;
    for name in [
        "type", "mod", "enum", "match", "loop", "struct", "ref", "move", "for",
    ] {
        assert!(api.contains(&format!("r#{name}")), "{api}");
    }
    assert!(api.contains("topics = [\"struct\"]"), "{api}");
}

#[test]
fn sdk_spec_rejects_ambiguous_void_and_error_tags_through_nested_types() {
    let void = "indistinguishable from None";
    let err = "indistinguishable from Err";
    for (ty, reason) in [
        ("Option<()>", void),
        ("Option<Option<u32>>", void),
        ("Option<Result<(),Error>>", void),
        ("Option<Result<Option<u32>,Error>>", void),
        ("Result<Error,Error>", err),
        ("Result<Result<u32,Error>,Error>", err),
        ("Result<Option<Error>,Error>", err),
        ("Result<Option<Result<u32,Error>>,Error>", err),
        ("(u32,Vec<Map<Symbol,Option<Result<(),Error>>>>)", void),
        ("Map<Result<Option<Error>,Error>,u32>", err),
    ] {
        let msg = error(&format!(
            "type Item={ty}; #[contractimpl] impl Test {{ pub fn read(x:Item) {{}} }}"
        ));
        assert!(msg.contains(reason), "{ty}: {msg}");
    }
    for declaration in [
        "#[contracttype] struct Item { data: Bad }",
        "#[contracttype] struct Item(Bad);",
        "#[contracttype] enum Item { Set(Bad), Clear }",
        "#[contractevent] struct Item { data: Bad }",
        "#[contractclient] trait Item { fn get()->Bad; }",
    ] {
        let msg = error(&format!(
            "type Bad=Result<Option<soroban_sdk::Error>,Error>; {declaration}
             #[contractimpl] impl Test {{ pub fn get() {{}} }}"
        ));
        assert!(msg.contains(err), "{declaration}: {msg}");
    }
    let msg = error("#[contractimpl] impl Test { pub fn read()->Option<Result<(),Error>> {None} }");
    assert!(msg.contains(void), "{msg}");
}

#[test]
fn sdk_spec_keeps_valid_tag_pairs_and_local_discriminants() {
    let body = r#"#[contractimpl] impl Test {
        pub fn parse(v:Option<Result<u32,Error>>, a:Result<Option<u32>,Error>,
            b:Option<Val>, c:Result<Val,Error>, d:Option<((),)>) -> bool reads {} {
            let nested:Option<Result<(),Error>> = Some(Ok(()));
            let fallback:Result<Result<u32,Error>,Error> = Ok(Ok(1));
            nested.is_some() && fallback.is_ok()
        }
    }"#;
    model(body);
    let wasm = compile_unverified(&contract(body)).unwrap().wasm;
    let api = interface(&wasm, "Nested").unwrap().source;
    assert!(
        api.contains("v: Option<Result<u32, soroban_sdk::Error>>"),
        "{api}"
    );
    assert!(api.contains("d: Option<((),)>"), "{api}");
}

#[test]
fn explicit_unit_outputs_survive_xdr_interface_and_client_round_trips() {
    use rattle_soroban::inspect_sdk_wasm;
    use stellar_xdr::{ScSpecEntry, ScSpecTypeDef::Void};
    let body = r#"type Unit = ();
        #[contractimpl] impl Test {
            pub fn __constructor() -> () reads {} {}
            pub fn implicit() reads {} {}
            pub fn explicit() -> () reads {} {}
            pub fn alias() -> Unit reads {} { () }
        }"#;
    let wasm = compile_unverified(&contract(body)).unwrap().wasm;
    let info = inspect_sdk_wasm(&wasm).unwrap();
    let mut names = vec![];
    for entry in &info.specification {
        let ScSpecEntry::FunctionV0(f) = entry else {
            panic!("unexpected spec item {entry:?}");
        };
        let name = f.name.0.to_utf8_string().unwrap();
        if name == "implicit" {
            assert!(f.outputs.is_empty());
        } else {
            assert_eq!(f.outputs.as_slice(), &[Void], "{name}");
        }
        names.push(name);
    }
    names.sort();
    assert_eq!(names, ["__constructor", "alias", "explicit", "implicit"]);
    let schema = interface(&wasm, "Hooks").unwrap();
    let remote = client(&wasm, "Remote").unwrap();
    for methods in [&schema.source, &remote] {
        assert!(methods.contains("fn implicit();"));
        assert!(methods.contains("fn explicit() -> ();"));
        assert!(methods.contains("fn alias() -> ();"));
    }
    assert!(schema.source.contains("fn __constructor() -> ();"));
    assert!(!remote.contains("__constructor"));
    // Interfaces canonicalize method order. Compare exact XDR entries.
    let mut xdr = Limited::new(schema.spec.as_slice(), Limits::none());
    let mut remaining = info.specification;
    while !xdr.inner.is_empty() {
        assert!(remaining.remove(&ScSpecEntry::read_xdr(&mut xdr).unwrap()));
    }
    assert!(remaining.is_empty());
    let (_, required) = schema.source.split_once("#[contractinterface]").unwrap();
    model(&format!("{body}\n#[contractinterface]{required}"));
}

#[test]
fn a_unit_return_with_a_different_output_count_fails_abi_validation() {
    for (declaration, implementation, required) in [
        ("-> ()", "", "an explicit `-> ()` (one Void output)"),
        ("", "-> ()", "an implicit unit return (no outputs)"),
    ] {
        let problem = error(&format!(
            "#[contractinterface] trait Hooks {{ fn execute() {declaration}; }}
             #[contractimpl] impl Test {{ pub fn execute() {implementation} {{}} }}"
        ));
        assert!(
            problem.contains(&format!("Hooks::execute requires {required}")),
            "{problem}"
        );
    }
}

#[test]
fn sdk_exports_only_reachable_types_and_events() {
    let wasm = compile_unverified(include_str!("../parity/journal/contract.rt"))
        .unwrap()
        .wasm;
    let api = interface(&wasm, "Journal").unwrap().source;
    assert!(api.contains("struct Receipt") && api.contains("struct Credited"));
    assert!(api.contains("enum Error"));
    assert!(!api.contains("Draft") && !api.contains("Cancelled"));
}

#[test]
fn nested_payload_types_and_helper_events_are_reachable() {
    let source = contract(
        r#"#[contracttype] struct Item(u64);
        #[contracttype] enum Row { Item(Item) }
        #[contractevent] struct Saved { rows: Vec<Row> }
        fn publish(e: &Env, rows: Vec<Row>) {Saved { rows }.publish(e);}
        #[contractimpl] impl Test {
            pub fn save(e: Env, rows: Vec<Row>) {publish(&e,rows);}
            pub fn maybe(a:Map<Symbol, Option<Row>>) -> (Map<Symbol,Option<Row>>,) {(a,)}
        }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    let api = interface(&wasm, "Db").unwrap().source;
    assert!(
        api.contains("struct Item") && api.contains("enum Row") && api.contains("struct Saved")
    );
}

#[test]
fn a_multibyte_function_comment_is_truncated_at_a_character_boundary() {
    let body = format!(
        "#[contractimpl] impl Test {{ /// {}✨\n pub fn city() {{}} }}",
        "a".repeat(1023)
    );
    let wasm = compile_unverified(&contract(&body)).unwrap().wasm;
    assert!(wasm.windows(1023).any(|s| s == [b'a'; 1023]));
    assert!(!wasm.windows(3).any(|s| s == "✨".as_bytes()));
}

#[test]
fn a_missing_separator_in_metadata_reports_a_parse_error() {
    let msg = error(r#"contractmeta!(key="asset" val="XLM");"#);
    assert!(msg.contains("expected"), "{msg}");
}

#[test]
fn attributes_cannot_change_type_aliases_in_another_build() {
    let msg = error("#[cfg(test)] type Amount = i128;");
    assert!(msg.contains("concrete Soroban type"), "{msg}");
}

#[test]
fn soroban_rejects_an_export_above_the_host_argument_limit_before_writing_wasm() {
    let args = (0..33)
        .map(|i| format!("a{i}: u32"))
        .collect::<Vec<_>>()
        .join(", ");
    let reason = error(&format!(
        "#[contractimpl] impl Test {{ pub fn first({args}) -> u32 {{ a0 }} }}"
    ));
    assert!(
        reason.contains("first") && reason.contains("at most 32 arguments"),
        "{reason}"
    );
}

#[test]
fn an_event_with_only_indexed_fields_keeps_its_empty_data_map() {
    model(
        r#"
        #[contractevent]
        pub struct Selected { #[topic] pub id: u32 }
        #[contractimpl]
        impl Test {
            pub fn choose(env: Env, id: u32)
                emits { Selected(id) }
            { Selected { id }.publish(&env); }
        }"#,
    );
}

#[test]
fn a_module_comment_can_precede_the_no_std_attribute() {
    let source = contract("#[contractimpl] impl Test { pub fn active() -> bool { true } }");
    let documented = format!("//! Internal guide.\n{source}");
    assert_eq!(
        compile_unverified(&documented).unwrap().wasm,
        compile_unverified(&source).unwrap().wasm
    );
}

#[test]
fn import_documentation_is_not_an_entry_point_description() {
    let source = contract("#[contractimpl] impl Test {pub fn active() -> bool {true} }");
    let documented = source.replace(
        "use soroban_sdk",
        "/// Import the contract macros.\nuse soroban_sdk",
    );
    assert_eq!(
        compile_unverified(&documented).unwrap().wasm,
        compile_unverified(&source).unwrap().wasm
    );
}

#[test]
fn crate_documentation_does_not_enable_other_inner_attributes() {
    let source = contract("#[contractimpl] impl Test {pub fn active() -> bool {true} }");
    let conditional = format!("//! Scoped\n#![cfg(test)]\n{source}");
    assert!(compile_unverified(&conditional).is_err());
}

#[test]
fn val_default_is_wire_void() {
    model("#[contractimpl] impl Test {pub fn none(_: Env) -> Val reads {} { Val::default() } }");
}

#[test]
fn an_option_can_supply_the_default_for_a_signed_amount() {
    model("#[contractimpl] impl Test {pub fn credit(x: Option<i128>) -> i128 ensures { result == x.unwrap_or(0) } {x.unwrap_or_default()} }");
}

#[test]
fn a_boolean_option_defaults_to_false() {
    model("#[contractimpl] impl Test {pub fn flag(x: Option<bool>) -> bool ensures { result == x.unwrap_or(false) } {x.unwrap_or_default()} }");
}

#[test]
fn a_missing_address_cannot_default_to_void() {
    assert!(error("#[contractimpl] impl Test {pub fn user(x: Option<Address>) -> Address {x.unwrap_or_default()} }").contains("default"));
}

#[test]
fn storage_uses_the_binding_type_for_a_missing_value_default() {
    model(
        r#"const N:Symbol=symbol_short!("N");
    #[contractimpl] impl Test {
        pub fn amount(e:Env) -> u32
            reads { instance[N] }
            ensures {result == old(instance[N]).unwrap_or(0)}
        {let value:u32=e.storage().instance().get(&N).unwrap_or_default(); value}
    }"#,
    );
}

#[test]
fn changing_a_field_preserves_siblings_after_a_compound_assignment() {
    model(
        r#"#[contracttype] struct Entry {n:u32, used:bool}
        #[contractimpl] impl Test {
            pub fn bump(x:Entry) -> Entry ensures {result.used == x.used && result.n == x.n + 1} {
                let mut saved = x;
                saved.n += 1;
                saved
            }
        }"#,
    );
}

#[test]
fn changing_a_nested_tuple_preserves_other_fields() {
    model(
        r#"#[contracttype] struct Entry {pair:(u32, bool), last:u32}
        #[contractimpl] impl Test {
            pub fn change(x: Entry, n:u32) -> Entry
                ensures {result.pair.0 == n && result.pair.1 == x.pair.1 && result.last == x.last}
            {let mut saved = x; saved.pair.0 = n; saved}
        }"#,
    );
}

#[test]
fn a_scalar_compound_assignment_reads_the_left_side_after_the_right_side() {
    model("#[contractimpl] impl Test {pub fn run() -> u32 ensures {result == 9} { let mut n=2u32; n += {n=7;2}; n }}");
}

#[test]
fn a_field_compound_assignment_observes_right_side_mutations() {
    model("#[contractimpl] impl Test {pub fn run() -> (u32,u32) ensures {result.0==9 && result.1==4} {let mut row=(1u32,0u32); row.0 += {row.0=7;row.1=4;2}; row }}");
}

#[test]
fn a_member_assignment_cannot_change_an_immutable_binding() {
    assert!(
        error("#[contractimpl] impl Test {pub fn change(x:(u32,u32)){x.1=2;} }")
            .contains("needs let mut")
    );
}

#[test]
fn an_unknown_member_cannot_be_created_by_assignment() {
    assert!(
        error("#[contractimpl] impl Test {pub fn change(){let mut x=(1u32,true); x.2=4;} }")
            .contains("unknown field 2")
    );
}

#[test]
fn a_tuple_struct_update_keeps_its_ordinal_layout() {
    model(
        r#"#[contracttype] struct Ticket(u32, bool);
        #[contractimpl] impl Test {
            pub fn use_ticket(x:Ticket) -> Ticket
                ensures { result.0 == x.0 && result.1 }
            {let mut saved = x; saved.1 = true; saved}
        }"#,
    );
}

#[test]
fn changing_the_target_inside_a_conditional_is_visible_to_compound_assignment() {
    model("#[contractimpl] impl Test {pub fn run(change: bool) -> u32 ensures {result == (if change {9} else {4})} { let mut n=2u32; n += {if change {n=7;} 2}; n }}");
}

#[test]
fn optimized_option_unwrap_preserves_an_arithmetic_trap() {
    model(
        r#"use soroban_sdk::unwrap::UnwrapOptimized;
        #[contractimpl] impl Test {
            pub fn add(n:u64) -> u64
                ensures {result == n + 1}
                traps_if {n == 18446744073709551615u64}
            {n.checked_add(1).unwrap_optimized()}
        }"#,
    );
}

#[test]
fn optimized_storage_unwrap_requires_the_same_value_type_as_unwrap() {
    let src = contract(
        r#"#[contractimpl] impl Test {
        pub fn read(e:Env) -> i32 {e.storage().instance().get(&symbol_short!("X")).unwrap_optimized()}
    }"#,
    );
    assert_eq!(
        compile_unverified(&src).unwrap().wasm,
        compile_unverified(&src.replace("unwrap_optimized", "unwrap"))
            .unwrap()
            .wasm
    );
}

#[test]
fn into_converts_fixed_size_bytes_to_bytes_in_a_typed_position() {
    let src = contract("#[contractimpl] impl Test {pub fn data(x:BytesN<32>)->Bytes {x.into()} }");
    assert_eq!(
        compile_unverified(&src).unwrap().wasm,
        compile_unverified(&src.replace("x.into()", "x.to_bytes()"))
            .unwrap()
            .wasm
    );
}

#[test]
fn into_cannot_retag_bytes_as_an_address() {
    assert!(
        error("#[contractimpl] impl Test {pub fn user(x:BytesN<32>)->Address {x.into()} }")
            .contains("into")
    );
}

#[test]
fn derived_defaults_use_the_named_field_layout() {
    model(
        r#"#[contracttype] #[derive(Default)] struct Quota {used:i128, active:bool}
        #[contractimpl] impl Test {
            pub fn amount(q:Option<Quota>) -> i128
                ensures {result == q.unwrap_or(Quota {used:0,active:false}).used}
            {q.unwrap_or_default().used}
        }"#,
    );
}

#[test]
fn defaults_for_tuple_structs_preserve_member_order() {
    model(
        r#"#[contracttype] #[derive(Default)] struct Quota(i128, bool);
        #[contractimpl] impl Test {
            pub fn init() -> Quota ensures {result.0 == 0 && !result.1} { Quota::default() }
        }"#,
    );
}

#[test]
fn an_ordinary_record_has_no_implicit_default() {
    assert!(error("#[contracttype] struct R {x:i32} #[contractimpl] impl Test {pub fn f(q:Option<R>)->R {q.unwrap_or_default()}}").contains("default"));
}

#[test]
fn unsupported_fields_cannot_acquire_defaults_from_an_enclosing_record() {
    assert!(error("#[contracttype] #[derive(Default)] struct R {user:Address} #[contractimpl] impl Test {pub fn f()->R {R::default()}}").contains("Address"));
}

#[test]
fn default_derivation_on_an_sdk_enum_requires_a_marked_unit_case() {
    assert!(error("#[contracttype] #[derive(Default)] enum Choice {A,B}").contains("Default"));
    for declaration in [
        "#[contracttype] enum Choice {#[default] A,B}",
        "#[contracttype] #[derive(Default)] enum Choice {#[default] A, #[default] B}",
        "#[contracttype] #[derive(Default)] enum Choice {#[default] #[default] A,B}",
        "#[contracttype] #[derive(Default)] enum Choice {A, #[default] B(u32)}",
        "#[contracttype] #[derive(Default)] enum Choice {A, #[default()] B}",
        "#[contracttype] #[derive(Default)] enum Choice {A, #[default] #[non_exhaustive] B}",
        "#[contracterror] #[derive(Default)] enum Choice {A=1,B=2}",
    ] {
        let why = error(declaration);
        assert!(why.contains("Default"), "{declaration}: {why}");
    }
    assert!(error(
        "#[contracttype] enum Stage { Open, Closed }
        #[contractimpl] impl Test { pub fn get()->Stage {Stage::default()} }"
    )
    .contains("no derived default"));
}

#[test]
fn sdk_enum_defaults_match_explicit_variants_including_nested_and_numbered_values() {
    let source = r#"
        #[contracttype] #[derive(Default)] pub enum Stage { Closed(u32), #[default] Open }
        #[contracttype] #[repr(u32)] #[derive(Default)] pub enum Rate { Free=0, #[default] Normal=37 }
        #[contracterror] #[repr(u32)] #[derive(Default)] pub enum Error { Unknown=1, #[default] Missing=5 }
        #[contracttype] #[derive(Default)] pub struct Config {stage:Stage, rate:Rate}
        #[contractimpl] impl Test {
            pub fn fresh()->Config reads {} { Config::default() }
            pub fn stage()->Stage reads {} { Default::default() }
            pub fn rate()->Rate ensures {result == Rate::Normal} { Rate::default() }
            pub fn missing()->bool ensures { result } { matches!(Error::default(), Error::Missing) }
        }"#;
    model(source);
    let explicit = source
        .replace(
            "Config::default()",
            "Config{rate:Rate::Normal,stage:Stage::Open}",
        )
        .replace("Default::default()", "Stage::Open")
        .replace("Rate::default()", "Rate::Normal")
        .replace("Error::default()", "Error::Missing");
    let guest = |body: &str| compile_unverified(&contract(body)).unwrap().wasm;
    assert_eq!(guest(source), guest(&explicit));
    assert!(
        crate::rejected(&source.replace("result == Rate::Normal", "result == Rate::Free"))
            .contains("ensures")
    );
}

#[test]
fn a_numbered_storage_default_respects_existing_values() {
    model(
        r#"
        const LEVEL:Symbol=symbol_short!("level");
        #[contracttype] #[derive(Default)] #[repr(u32)]
        pub enum Level { Manual=1, #[default] Automatic=23 }
        #[contractimpl] impl Test {
            pub fn level(e:Env) -> Level
                reads { instance[LEVEL] }
                ensures { result == old(instance[LEVEL]).unwrap_or(Level::Automatic) }
            {
                e.storage().instance().get::<_,Level>(&LEVEL).unwrap_or_default()
            }
        }"#,
    );
}

#[test]
fn a_let_else_return_only_executes_on_a_missing_input() {
    model("#[contractimpl] impl Test {pub fn get(q:Option<u32>)->u32 ensures {result == q.unwrap_or(7)} { let Some(n) = q else {return 7;}; n }}");
}

#[test]
fn a_let_else_block_cannot_continue_without_a_binding() {
    assert!(error(
        "#[contractimpl] impl Test {pub fn get(q:Option<u32>)->u32 { let Some(n) = q else {}; n }}"
    )
    .contains("return"));
}

#[test]
fn a_let_else_cannot_read_the_missing_payload() {
    assert!(error("#[contractimpl] impl Test {pub fn get(q:Option<u32>)->u32 { let Some(n) = q else {return n;}; n }}").contains("n"));
}

#[test]
fn the_source_prover_sees_both_paths_of_a_nested_record_update() {
    let source = model(
        r#"#[contracttype] struct Item {amount:u32}
        #[contractimpl] impl Test {
            pub fn pick(row:(Item,u32), reset:bool) -> u32
                ensures {result == (if reset {1} else {row.0.amount + 1})}
            {let mut x=row; if reset {x.0.amount=0;} x.0.amount + 1}
        }"#,
    );
    assert!(
        source.contains("fn claim_pick_0_path_0(v0: u32)"),
        "{source}"
    );
    assert!(source.contains("fn claim_pick_0_path_1()"), "{source}");
}

#[test]
fn changing_the_reset_amount_cannot_satisfy_the_same_claim() {
    crate::rejected(
        r#"#[contracttype] struct Item {amount:u32}
        #[contractimpl] impl Test {
            pub fn pick(row:(Item,u32), reset:bool) -> u32
                ensures {result == (if reset {1} else {row.0.amount + 1})}
            {let mut x=row; if reset {x.0.amount=1;} x.0.amount + 1}
        }"#,
    );
}

#[test]
fn a_local_scalar_update_preserves_its_branch_in_the_source_proof() {
    let proof = model(
        r#"#[contractimpl] impl Test {
        pub fn pick(n:u32, reset:bool) -> u32
            ensures {result == (if reset {1} else {n + 1})}
        {let mut x=n; if reset {x=0;} x + 1}
    }"#,
    );
    assert!(proof.contains("fn claim_pick_0_path_1()"), "{proof}");
}

#[test]
fn ignored_argument_prefixes_never_reach_the_sdk_spec() {
    let src = contract("#[contractimpl] impl Test {pub fn amount(___amount:u32)->u32 {___amount}}");
    let plain = src.replace("___amount", "amount");
    assert_eq!(
        compile_unverified(&src).unwrap().wasm,
        compile_unverified(&plain).unwrap().wasm
    );
}

#[test]
fn a_local_argument_name_may_be_longer_than_its_wire_name() {
    let src = contract(
        "#[contractimpl] impl Test {pub fn accept(__abcdeabcdeabcdeabcdeabcdeabcde:u32){} }",
    );
    assert!(compile_unverified(&src).is_ok());
}

#[test]
fn two_arguments_cannot_share_a_normalized_external_name() {
    assert!(
        error("#[contractimpl] impl Test {pub fn update(_amount:u32,amount:u32){} }")
            .contains("duplicate")
    );
}

#[test]
fn prefixed_names_remain_available_in_the_method_body_and_clauses() {
    model("#[contractimpl] impl Test {pub fn add(_amount:u32)->u32 ensures {result==_amount+1} {_amount+1} }");
}

#[test]
fn an_implementation_can_prefix_an_interface_argument() {
    let src=contract("#[contractinterface] pub trait Counter { fn first(n:u32)->u32; } #[contractimpl] impl Test {pub fn first(_n:u32)->u32 {12} }");
    compile_unverified(&src).unwrap();
}

#[test]
fn a_default_derived_on_an_event_cannot_be_mistaken_for_a_contract_type() {
    assert!(
        error("#[contractevent] #[derive(Default)] struct Notice {n:u32}")
            .contains("contract type struct")
    );
}

#[test]
fn an_optional_field_in_a_derived_default_is_absent() {
    model(
        r#"#[contracttype] #[derive(Default)] struct Record{tag:Option<Symbol>}
        #[contractimpl] impl Test { pub fn create()->Record ensures {result.tag.is_none()} {Record::default()} }"#,
    );
}

#[test]
fn a_token_argument_tuple_is_packed_once_without_reading_back_each_field() {
    let wasm = compile_unverified(&contract(
        r#"use soroban_sdk::token::TokenArgs;
        #[contractimpl] impl Test {
            pub fn approve(e:Env, owner:Address, spender:Address, amount:i128, end:u32) -> Vec<Val> {
                let args = TokenArgs::approve(&owner, &spender, &amount, &end);
                args.into_val(&e)
            }
        }"#,
    )).unwrap().wasm;
    let imports = Parser::new(0)
        .parse_all(&wasm)
        .find_map(|section| match section.unwrap() {
            Payload::ImportSection(entries) => Some(
                entries
                    .into_iter()
                    .map(|entry| {
                        let entry = entry.unwrap();
                        (entry.module, entry.name)
                    })
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .unwrap();
    // Protocol 30 vector operations. One vec_new_from_linear_memory,
    // and no vec_get imports to reconstruct a vector already in hand.
    assert!(imports.contains(&("v", "g")));
    assert!(!imports.contains(&("v", "1")));
}

#[test]
fn a_handled_local_failure_does_not_publish_an_error_enum() {
    let source = include_str!("../parity/presence/contract.rt");
    let api = |src: &str| {
        let wasm = compile_unverified(src).unwrap().wasm;
        interface(&wasm, "Presence").unwrap().source
    };
    let local = api(source);
    assert!(
        local.contains("fn quote(") && !local.contains("QuoteError"),
        "{local}"
    );
    let exported = format!(
        r#"{source}
        #[contractimpl] impl Presence {{
            pub fn require_open(allowed:bool)->Result<(),QuoteError> {{
                if allowed {{Ok(())}} else {{Err(QuoteError::Expired)}}
            }}
        }}"#
    );
    assert!(api(&exported).contains("enum QuoteError"));
}
