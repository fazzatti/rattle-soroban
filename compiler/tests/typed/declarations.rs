use crate::{contract, diagnostic};
use rattle_soroban::{compile, compile_unverified};

#[test]
fn a_dialect_is_still_required_for_typed_programs() {
    let error = compile_unverified("#![soroban]\n#[contract] pub fn a() {}")
        .err()
        .unwrap();
    assert!(error.contains("start the file"), "{error}");
}

#[test]
fn malformed_declared_types_point_at_the_parse_error() {
    let error = diagnostic("#[contract] pub fn a(value:){}");
    assert!(error.contains("Line 3, column 28"), "{error}");
}

#[test]
fn empty_programs_cannot_pass_by_vacuity() {
    let error = compile(&contract("fn helper(){}"), true).err().unwrap();
    assert!(error.contains("at least one"), "{error}");
}

#[test]
fn duplicate_function_attributes_are_rejected() {
    let error = diagnostic(r#"#[contract] #[inline] pub fn price(){}"#);
    assert!(error.contains("unexpected additional attribute"), "{error}");
}

#[test]
fn an_attribute_must_be_a_single_identifier() {
    let error = diagnostic(r#"#[sdk::contract] pub fn deposit(){}"#);
    assert!(error.contains("expected a Soroban attribute"), "{error}");
}

#[test]
fn the_export_attribute_requires_public_visibility() {
    let error = diagnostic(r#"#[contract] fn deposit(){}"#);
    assert!(error.contains("use #[contract] pub fn"), "{error}");
}

#[test]
fn a_generic_export_is_not_a_concrete_interface() {
    let error = diagnostic(r#"#[contract] pub fn order<T>(v:T){}"#);
    assert!(error.contains("concrete"), "{error}");
}

#[test]
fn tuple_parameters_need_a_name() {
    let error = diagnostic(r#"#[contract] pub fn order((x,y):(u32,u32)){}"#);
    assert!(error.contains("named contract argument"), "{error}");
}

#[test]
fn a_signature_cannot_introduce_the_same_variable_twice() {
    let error = diagnostic(r#"#[contract] pub fn bad(x:u32,x:u32){}"#);
    assert!(error.contains("duplicate or reserved argument"), "{error}");
}

#[test]
fn methods_cannot_take_a_rust_receiver() {
    let error = diagnostic(r#"#[contract] pub fn order(&self){}"#);
    assert!(error.contains("named contract argument"), "{error}");
}

#[test]
fn constructors_must_return_void() {
    let error = diagnostic(r#"#[contract] pub fn __constructor()->u32{1}"#);
    assert!(error.contains("__constructor must return"), "{error}");
}

#[test]
fn a_storage_slot_requires_a_durability_class() {
    let error = diagnostic(r#"static Price:u32;"#);
    assert!(error.contains("storage needs"), "{error}");
}

#[test]
fn tables_require_both_type_arguments() {
    let error = diagnostic(r#"#[persistent] static T:Table<Address>;"#);
    assert!(error.contains("Table needs"), "{error}");
}

#[test]
fn tables_cannot_be_unparameterized() {
    let error = diagnostic(r#"#[temporary] static Used:Table;"#);
    assert!(error.contains("Table needs"), "{error}");
}

#[test]
fn unannotated_records_cannot_silently_become_public() {
    let error = diagnostic(r#"struct P{x:u32}"#);
    assert!(error.contains("expected #[contracttype] or"), "{error}");
}

#[test]
fn tuple_events_need_field_names_for_the_event_schema() {
    let error = diagnostic(r#"#[contractevent] struct Pair(u32,u32);"#);
    assert!(error.contains("named fields for an event"), "{error}");
}

#[test]
fn the_same_record_field_cannot_be_specified_twice() {
    let error = diagnostic(r#"#[contracttype] struct P{x:u32,x:u32}"#);
    assert!(error.contains("duplicate field x"), "{error}");
}

#[test]
fn ordinary_fields_cannot_be_topics() {
    let error = diagnostic(r#"#[contracttype] struct P{#[topic] x:u32}"#);
    assert!(error.contains("only event fields"), "{error}");
}

#[test]
fn the_topic_prefix_counts_toward_the_index_limit() {
    let error = diagnostic(
        r#"#[contractevent] struct E{#[topic] a:u32,#[topic] b:u32,#[topic] c:u32,#[topic] d:u32}"#,
    );
    assert!(error.contains("up to three indexed"), "{error}");
}

#[test]
fn event_prefixes_must_be_symbols() {
    let error = diagnostic(r#"#[contractevent(4)] struct E{n:u32}"#);
    assert!(error.contains("expected a symbol"), "{error}");
}

#[test]
fn plain_enums_need_an_explicit_representation() {
    let error = diagnostic(r#"enum Choice{Left,Right}"#);
    assert!(error.contains("expected #[contracterror]"), "{error}");
}

#[test]
fn case_names_are_unique_across_enum_representations() {
    let error = diagnostic(r#"#[contracttype] enum Side{Buy,Buy=1}"#);
    assert!(error.contains("duplicate variant Buy"), "{error}");
}

#[test]
fn error_codes_cannot_alias() {
    let error = diagnostic(r#"#[contracterror] enum Bad{One=42,Two=42}"#);
    assert!(error.contains("duplicate enum value 42"), "{error}");
}

#[test]
fn contract_errors_require_explicit_codes() {
    let error = diagnostic(r#"#[contracterror] enum Bad{Oops}"#);
    assert!(error.contains("explicit integer codes"), "{error}");
}

#[test]
fn contract_errors_reject_negative_codes() {
    let error = diagnostic(r#"#[contracterror] enum Bad{Oops=-5}"#);
    assert!(error.contains("unsigned 32-bit literal"), "{error}");
}

#[test]
fn malformed_enum_discriminants_are_diagnosed() {
    let error = diagnostic(r#"#[contracttype] enum Bad{Oops=4294967296}"#);
    assert!(error.contains("unsigned 32-bit literal"), "{error}");
}

#[test]
fn codes_and_union_variants_cannot_be_mixed() {
    let error = diagnostic(r#"#[contracttype] enum Side{Buy,Sell=2}"#);
    assert!(error.contains("either integer codes"), "{error}");
}

#[test]
fn imports_are_not_silently_ignored() {
    let error = diagnostic(r#"use secret::body;"#);
    assert!(error.contains("expected a function"), "{error}");
}

#[test]
fn constants_must_have_known_types() {
    let error = diagnostic(r#"const X: Unknown=0;"#);
    assert!(error.contains("unknown Soroban type"), "{error}");
}

#[test]
fn a_function_cannot_shadow_a_builtin() {
    let error = diagnostic(r#"#[contract] pub fn Symbol(){}"#);
    assert!(
        error.contains("duplicate or reserved declaration"),
        "{error}"
    );
}

#[test]
fn protocol_callback_names_are_reserved() {
    let error = diagnostic(r#"#[contract] pub fn __hidden(){}"#);
    assert!(error.contains("reserved contract entry"), "{error}");
}

#[test]
fn a_trait_must_identify_its_purpose() {
    let error = diagnostic(r#"trait Oracle {fn get()->u32;}"#);
    assert!(error.contains("expected #[contractclient]"), "{error}");
}

#[test]
fn interface_methods_must_not_have_default_bodies() {
    let error = diagnostic(r#"#[contractclient] trait Oracle {fn get()->u32{1}}"#);
    assert!(error.contains("clients contain unique"), "{error}");
}

#[test]
fn associated_items_do_not_belong_in_clients() {
    let error = diagnostic(r#"#[contractclient] trait Oracle {type Price;}"#);
    assert!(error.contains("clients contain unique"), "{error}");
}

#[test]
fn an_argument_cannot_shadow_a_storage_slot() {
    let error = diagnostic(r#"#[instance] static T:u32; #[contract] pub fn get(T:u32){}"#);
    assert!(error.contains("argument shadows storage T"), "{error}");
}

#[test]
fn interface_names_fit_into_symbols() {
    let error = diagnostic(r#"#[contract] pub fn this_name_exceeds_the_symbol_wire_limit(){}"#);
    assert!(error.contains("at most 32 bytes"), "{error}");
}

#[test]
fn soroban_has_no_floating_point_parameter() {
    let error = diagnostic(r#"#[contract] pub fn f(a:f32){}"#);
    assert!(error.contains("unknown Soroban type f32"), "{error}");
}

#[test]
fn wrong_generic_arity_points_at_the_type() {
    let error = diagnostic(r#"#[contract] pub fn f(a:Map<u32>){}"#);
    assert!(error.contains("invalid type parameters for Map"), "{error}");
}

#[test]
fn raw_pointers_cannot_cross_the_abi() {
    let error = diagnostic(r#"#[contract] pub fn f(a:*const u32){}"#);
    assert!(error.contains("unsupported Soroban type"), "{error}");
}

#[test]
fn results_cannot_hide_untyped_error_codes() {
    let error = diagnostic(r#"#[contract] pub fn f(a:Result<bool,u32>){}"#);
    assert!(
        error.contains("Result needs a contract error type"),
        "{error}"
    );
}

#[test]
fn nested_option_would_confuse_none_and_some_none() {
    let error = diagnostic(r#"#[contract] pub fn get(v:Option<Option<u32>>){}"#);
    assert!(error.contains("distinguishable from Void"), "{error}");
}

#[test]
fn unknown_function_result_types_are_rejected() {
    let error = diagnostic(r#"#[contract] pub fn f()->Bogus{0}"#);
    assert!(error.contains("unknown Soroban type Bogus"), "{error}");
}

#[test]
fn checked_field_references_include_event_payloads() {
    let error = diagnostic(r#"#[contractevent] struct Claimed{who:Unknown}"#);
    assert!(error.contains("unknown Soroban type Unknown"), "{error}");
}

#[test]
fn types_in_table_keys_are_validated() {
    let error = diagnostic(r#"#[persistent] static Slots: Table<Ghost,Address>;"#);
    assert!(error.contains("unknown Soroban type Ghost"), "{error}");
}

#[test]
fn client_references_are_checked_even_when_unused() {
    let error = diagnostic(r#"#[contractclient] trait Gateway{fn get()->Vec<Absent>;}"#);
    assert!(error.contains("unknown Soroban type Absent"), "{error}");
}

#[test]
fn struct_types_must_resolve_all_references() {
    let error = diagnostic(r#"#[contracttype] struct Body{a:Map<Address,NoBody>}"#);
    assert!(error.contains("unknown Soroban type NoBody"), "{error}");
}

#[test]
fn variant_payload_types_are_validated() {
    let error = diagnostic(r#"#[contracttype] enum Item{A(Invalid),B}"#);
    assert!(error.contains("unknown Soroban type Invalid"), "{error}");
}

#[test]
fn records_reject_two_attributes() {
    let error = diagnostic(r#"#[contracttype] #[extra] struct A { a:u32 }"#);
    assert!(error.contains("unexpected additional attribute"), "{error}");
}

#[test]
fn enum_attributes_are_unique() {
    let error = diagnostic(r#"#[contracttype] #[extra] enum E { One }"#);
    assert!(error.contains("unexpected additional attribute"), "{error}");
}

#[test]
fn traits_reject_mixed_attributes() {
    let error = diagnostic(r#"#[contractclient] #[extra] trait A { fn call(); }"#);
    assert!(error.contains("unexpected additional attribute"), "{error}");
}

#[test]
fn a_table_needs_type_level_keys() {
    let error = diagnostic(r#"#[persistent] static T:Table<1,u32>;"#);
    assert!(error.contains("Table needs"), "{error}");
}

#[test]
fn a_doc_comment_does_not_mark_an_event_topic() {
    let error = diagnostic(
        r#"#[contracttype] struct Entry{ #[doc="the value"] value: u32 } #[contract] pub fn run(){let a = E::B;}"#,
    );
    assert!(error.contains("unknown value"), "{error}");
}

#[test]
fn a_tuple_can_be_the_entire_value_of_a_storage_slot() {
    let body = r#"#[persistent] static Pair: (u32, u64);
#[contract] pub fn save(a:u32,b:u64) modifies { Pair } ensures { Pair == (a,b) } { Pair.set((a,b)); }"#;
    crate::model(body);
}

#[test]
fn a_topic_needs_a_literal_name() {
    let error = diagnostic(r#"#[contractevent(topics=[1])] struct Pay{amount:i128}"#);
    assert!(error.contains("topics must be string literals"), "{error}");
}

#[test]
fn a_topic_field_can_only_appear_once() {
    let error = diagnostic(r#"#[contractevent] struct Pay{#[topic] #[topic] owner:Address}"#);
    assert!(error.contains("repeated #[topic]"), "{error}");
}

#[test]
fn the_event_data_format_is_an_xdr_choice() {
    let error = diagnostic(r#"#[contractevent(data_format="tuple")] struct Pay{amount:i128}"#);
    assert!(error.contains("choose map, vec"), "{error}");
}

#[test]
fn an_event_cannot_override_its_prefix_twice() {
    let error = diagnostic(r#"#[contractevent(pay, other)] struct Pay{amount:i128}"#);
    assert!(error.contains("unexpected or repeated"), "{error}");
}

#[test]
fn a_single_value_event_has_one_data_field() {
    let error = diagnostic(
        r#"#[contractevent(topics=["pay"],data_format="single-value")] struct Pay{x:i128,y:i128}"#,
    );
    assert!(error.contains("exactly one data field"), "{error}");
}

#[test]
fn event_topics_and_payloads_use_the_declared_layout() {
    crate::model(
        r#"
        #[contractevent(topics=["vault","mint"],data_format="single-value")]
        struct Mint{#[topic] who:Address,amount:i128}
        #[contractevent(data_format="vec")] struct Audit{amount:i128}
        #[contract] pub fn transfer(who:Address,n:i128)
            emits { Mint(who,n), Audit(n) }
        { Mint::emit(who,n); Audit::emit(n); }"#,
    );
}

#[test]
fn namespaced_type_paths_cannot_bypass_width_validation() {
    let message = diagnostic("#[contract] pub fn f(x:other::u32){}");
    assert!(message.contains("unsupported Soroban type"));
}

#[test]
fn the_return_value_is_unavailable_to_the_computation_it_specifies() {
    let reason = diagnostic("#[contract] pub fn value()->u32{result}");
    assert!(
        reason.contains("cannot execute a specification"),
        "{reason}"
    );
}

#[test]
fn an_executable_reference_is_a_persistent_hash_under_a_string_tag() {
    let error = diagnostic(r#"#[executable_ref] static Bad:Table<Symbol,BytesN<32>>;"#);
    assert!(error.contains("Table<String, BytesN<32>>"), "{error}");
}

#[test]
fn an_executable_reference_cannot_store_truncated_hashes() {
    let error = diagnostic(r#"#[executable_ref] static Bad:Table<String,BytesN<31>>;"#);
    assert!(error.contains("Table<String, BytesN<32>>"), "{error}");
}

#[test]
fn two_names_cannot_hide_an_alias_in_the_executable_reference_table() {
    let error = diagnostic(
        r#"#[executable_ref] static Blue:Table<String,BytesN<32>>;
        #[executable_ref] static Green:Table<String,BytesN<32>>;"#,
    );
    assert!(
        error.contains("only one executable reference table"),
        "{error}"
    );
}

#[test]
fn deleting_a_published_tag_is_not_a_valid_protocol_operation() {
    let error = diagnostic(
        r#"#[executable_ref] static Release:Table<String,BytesN<32>>;
        #[contract] pub fn revoke(tag:String) { Release.remove(tag); }"#,
    );
    assert!(
        error.contains("invalid storage operation Release.remove"),
        "{error}"
    );
}
