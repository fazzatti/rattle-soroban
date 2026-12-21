use crate::{contract, error, model};
use rattle_soroban::{client, compile_unverified, interface};
use stellar_xdr::{Limits, ReadXdr, ScMetaEntry};
use wasmparser::{Parser, Payload};

#[test]
fn literal_metadata_has_the_sdk_wire_shape() {
    let wasm = compile_unverified(&contract(
        r#"contractmeta!(val="Test 🪐",key="description");
        #[contractimpl] impl Test {pub fn get()->u32 {42}}"#,
    ))
    .unwrap()
    .wasm;
    let bytes = Parser::new(0)
        .parse_all(&wasm)
        .find_map(|v| match v.unwrap() {
            Payload::CustomSection(s) if s.name() == "contractmetav0" => Some(s.data()),
            _ => None,
        })
        .unwrap();
    let ScMetaEntry::ScMetaV0(m) = ScMetaEntry::from_xdr(bytes, Limits::none()).unwrap();
    assert_eq!(m.key.as_slice(), b"description");
    assert_eq!(m.val.as_slice(), "Test 🪐".as_bytes());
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
    assert!(error("type Entry<T>=Vec<T>;").contains("concrete"));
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
fn default_derivation_requires_a_struct() {
    assert!(error("#[contracttype] #[derive(Default)] enum Choice {A,B}").contains("Default"));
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
