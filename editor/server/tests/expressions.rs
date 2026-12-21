//! Member lookup for actual contract expressions, using the public protocol.
mod support;
use support::*;

#[test]
fn sdk_record_fields_are_typed_and_linked_to_the_declaring_record() {
    let fields = complete("fn check(c: ContractContext){ c.fn_| }");
    let item = &fields[0];
    assert_eq!(item["detail"], "fn_name: Symbol");
    assert!(item["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("#structfield.fn_name"));
    let nested = complete("fn check(i: SubContractInvocation) { i.context.contract.req| }");
    assert!(labels(&nested).contains(&"require_auth"));
}

#[test]
fn sdk_context_variants_offer_typed_payloads() {
    let item = &complete("fn f() { Context::Cont| }")[0];
    assert_eq!(item["insertText"], "Contract($0)");
    let hover = cursor(
        &mut ready(),
        "fn f() { Context::Con|tract(c) }",
        "textDocument/hover",
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Contract(ContractContext)"));
    let sig = cursor(
        &mut ready(),
        "fn f() { ContractExecutable::Wasm(|) }",
        "textDocument/signatureHelp",
    );
    assert_eq!(sig["signatures"][0]["parameters"][0]["label"], "BytesN<32>");
}

#[test]
fn unit_variants_have_no_parentheses_or_signature() {
    let items = complete("fn f() { InvokeError::Ab| }");
    assert_eq!(labels(&items), ["Abort"]);
    assert!(items[0].get("insertText").is_none());
    assert!(cursor(
        &mut ready(),
        "fn f() { InvokeError::Abort(|) }",
        "textDocument/signatureHelp"
    )
    .is_null());
}

#[test]
fn named_clients_use_the_trait_signature_for_bound_and_static_calls() {
    let items = complete(
        r#"#[contractclient(name="PolicyClient")] trait Policy { fn check(e: Env, a: Address) -> Result<bool, Denied>; }
    fn f(e: Env,a: Address) { let c=PolicyClient::new(&e,&a); c.| }"#,
    );
    assert_eq!(labels(&items), ["check", "try_check"]);
    assert_eq!(items[0]["labelDetails"]["detail"], "(a: &Address)");
    assert_eq!(items[0]["labelDetails"]["description"], "bool");
    assert_eq!(
        items[1]["labelDetails"]["description"],
        "Result<Result<bool, ConversionError>, Result<Denied, InvokeError>>"
    );
    let direct=complete("#[contractclient] trait Policy { fn check(e:Env,a:Address) -> Result<bool,Denied>; } fn f(){ Policy::check(id,a).is_| }");
    assert_eq!(labels(&direct), ["is_err", "is_ok"]);
}

#[test]
fn an_explicit_try_method_keeps_its_own_signature() {
    let items=complete("#[contractclient] trait Policy { fn read()->u32; fn try_read()->u64; } fn f(c:Policy){ c.try_read| }");
    assert_eq!(items[0]["labelDetails"]["description"], "u64");
}

#[test]
fn token_shorthand_adds_target_and_returns_wire_type() {
    let sig = cursor(
        &mut ready(),
        "fn f(){ token::transfer(t,from,|) }",
        "textDocument/signatureHelp",
    );
    assert_eq!(
        sig["signatures"][0]["label"],
        "fn transfer(token: Address, from: Address, to: MuxedAddress, amount: i128)"
    );
    let items = complete("fn f() { token::try_balance(t,who).unwrap().checked_a| }");
    assert_eq!(items[0]["labelDetails"]["description"], "Option<i128>");
}

#[test]
fn a_table_keeps_tuple_keys_together_while_a_method_is_incomplete() {
    let items =
        complete("#[persistent] static Votes: Table<(Address, u32), i128>; fn f(){ Votes.se| }");
    assert_eq!(
        items[0]["detail"],
        "fn set(key: (Address, u32), value: i128)"
    );
    let value = complete(
        "#[persistent] static Votes: Table<(Address,u32), i128>; fn f(){ Votes.get(k).checked_m| }",
    );
    assert!(labels(&value).contains(&"checked_mul"));
}

#[test]
fn storage_slots_offer_only_operations_for_their_domain() {
    let items = complete("#[instance] static Owner: Address; fn f() { Owner.| }");
    assert_eq!(labels(&items), ["get", "get_or", "has", "remove", "set"]);
    let read = complete("#[instance] static Owner: Address; fn f() ensures {Owner.|} {}");
    assert!(labels(&read).contains(&"read"));
    assert!(!labels(&read).contains(&"set"));
}

#[test]
fn a_stored_record_exposes_its_fields_in_a_proof() {
    let items=complete("struct Limit { cap: i128 } #[instance] static Policy: Limit; fn f() ensures { Policy.ca| } {}");
    assert_eq!(labels(&items), ["cap"]);
}

#[test]
fn return_tuple_fields_propagate_to_member_access_in_a_rule() {
    let items=complete("fn f() -> (u32, Map<Address, Vec<Symbol>>) ensures { result.1.get(who).unwrap().last().unwrap().to_sy| } {}");
    assert_eq!(labels(&items), ["to_symbol_val"]);
}

#[test]
fn tuple_literals_support_serialization_and_typed_access() {
    let serial = complete("fn f(a: Address,n:u32){ (a,n).to_x| }");
    assert_eq!(labels(&serial), ["to_xdr"]);
    let fields = complete("fn f(a: Address,n:u32){ let pair=(a,n); pair.0.req| }");
    assert!(labels(&fields).contains(&"require_auth"));
}

#[test]
fn if_let_exposes_the_payload_only_inside_the_success_branch() {
    let items = complete("fn f(address: Option<Address>) { if let Some(a) = address { a.req| } }");
    assert!(labels(&items).contains(&"require_auth"));
    let outside =
        complete("fn f(address: Option<Address>) { if let Some(a) = address {} else { a.| } }");
    assert!(outside.is_empty());
}

#[test]
fn match_bindings_infer_sdk_payloads_in_their_own_arm() {
    let items =
        complete("fn f(c: Context) { match c { Context::Contract(call) => call.fn_|, _ => 0 } }");
    assert_eq!(labels(&items), ["fn_name"]);
    let next =
        complete("fn f(c: Context) { match c { Context::Contract(call) => {}, _ => call.| } }");
    assert!(next.is_empty());
}

#[test]
fn match_arms_with_the_same_name_keep_their_result_types_separate() {
    let items =
        complete("fn f(x:Result<Symbol,Address>){ match x { Ok(a) => {}, Err(a) => a.req| } }");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn local_enum_payloads_use_the_variant_field_type() {
    let items=complete("enum Key { Owner(Address), Data(u32) } fn f(k: Key) { match k { Key::Owner(who) => who.req|, _ => 0 } }");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn storage_update_closures_have_scoped_typed_parameters() {
    let source =
        "fn f(env: Env){ env.storage().instance().update(&KEY, |v: Option<u32>| v.unwrap_or(0)); }";
    let mut server = ready();
    open(&mut server, source);
    let result = request(&mut server, "textDocument/hover", at(source, "unwrap_or"));
    assert!(result["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("default: u32"));
}

#[test]
fn vector_loop_items_carry_the_payload_of_fallible_iterations() {
    let items =
        complete("fn f(xs: Vec<Address>){ for item in xs.try_iter(){ item.unwrap().req| } }");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn map_items_can_be_destructured_after_try_iteration() {
    let items=complete("fn f(m:Map<Symbol,Address>){ for item in m.into_try_iter(){ let (key,owner)=item.unwrap(); owner.req| } }");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn the_question_mark_operator_propagates_a_fallible_return_type() {
    let items =
        complete("fn load()->Result<Address,Error>{} fn f(){ let account=load()?; account.req| }");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn nested_vector_flattening_retains_the_inner_type() {
    let items = complete("fn f(v: Vec<Vec<Address>>){ v.concat().first().unwrap().req| }");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn scalar_vectors_do_not_suggest_nested_vector_operations() {
    assert!(complete("fn f(v: Vec<u32>) { v.concat| }").is_empty());
}

#[test]
fn the_type_of_a_storage_key_flows_into_its_read_without_explicit_generics() {
    let text = include_str!("../../../examples/verified-counter/counter.rt").replacen(
        "get(&COUNT).unwrap_or(0)",
        "get(&COUNT).unwra|p_or(0)",
        1,
    );
    let entries = complete(&text);
    let unwrap = entries.iter().find(|x| x["label"] == "unwrap_or").unwrap();
    assert_eq!(unwrap["labelDetails"]["description"], "u32");
}

#[test]
fn import_completion_after_a_comma_does_not_leak_locals_or_call_syntax() {
    let items = complete("use soroban_sdk::{contract, token::{StellarAssetClient, |}};");
    assert_eq!(
        labels(&items),
        [
            "StellarAssetArgs",
            "StellarAssetClient",
            "TokenArgs",
            "TokenClient"
        ]
    );
    let items = complete("use soroban_sdk::{contract, vec|};");
    assert_eq!(labels(&items), ["vec"]);
    assert!(items[0].get("insertText").is_none());
}

#[test]
fn derive_hash_is_distinct_from_crypto_hash() {
    let hover = cursor(
        &mut ready(),
        "#[derive(Debug, Ha|sh)] struct C;",
        "textDocument/hover",
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("trait Hash"));
    let items = complete("#[derive(Clone, Par|)] struct C;");
    assert_eq!(labels(&items), ["PartialEq", "PartialOrd"]);
}

#[test]
fn a_later_contract_method_does_not_hide_an_earlier_local_binding() {
    let fields = complete(
        "impl C { fn test(e:Env){let mut empty=bytes!(&e); empty.ap|} fn empty(_:Env) -> Val {} }",
    );
    assert_eq!(labels(&fields), ["append"]);
}

#[test]
fn tuple_suggestions_label_the_individual_field_types() {
    let fields = complete("fn f(pair:(Address,u32)){ pair.| }");
    assert_eq!(fields[0]["detail"], "0: Address");
    assert_eq!(fields[1]["detail"], "1: u32");
    let hover = cursor(
        &mut ready(),
        "fn f(pair:(Address,u32)){ pair.1| }",
        "textDocument/hover",
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("1: u32"));
}

#[test]
fn options_for_event_attributes_explain_the_data_encoding() {
    let items = complete("#[contractevent(data_|)]");
    assert_eq!(labels(&items), ["data_format"]);
    assert!(items[0]["documentation"]["value"]
        .as_str()
        .unwrap()
        .contains("single-value"));
}

#[test]
fn record_literals_offer_their_declared_fields() {
    let fields =
        complete("struct Payment { asset: Address, amount:i128 } fn f(){ Payment { am| } }");
    assert_eq!(labels(&fields), ["amount"]);
}

#[test]
fn sdk_record_literals_include_field_types_and_no_methods() {
    let fields = complete("fn f(){ ContractExecutableRef { | } }");
    assert_eq!(labels(&fields), ["owner", "tag"]);
    assert_eq!(fields[1]["detail"], "tag: String");
}

#[test]
fn an_unnamed_method_with_no_documentation_does_not_steal_another_clients_docs() {
    let items=complete("#[contractclient] trait Prices {\n /// Return the quoted price.\n fn price()->i128; fn age()->u32; } fn f(c:Prices){ c.| }");
    let price = items.iter().find(|i| i["label"] == "price").unwrap();
    assert!(price["documentation"]
        .as_str()
        .unwrap()
        .contains("quoted price"));
    let age = items.iter().find(|i| i["label"] == "age").unwrap();
    assert!(!age["documentation"]
        .as_str()
        .unwrap()
        .contains("quoted price"));
}

#[test]
fn a_derived_default_has_a_constructor_and_the_right_return_type() {
    let items=complete("#[contracttype] #[derive(Clone, Default)] struct Balance { amount: i128 } fn f(){Balance::def|}");
    assert_eq!(items[0]["detail"], "fn default() -> Balance");
    let other = complete(
        "#[contracttype] #[derive(Clone)] struct Ledger { amount: i128 } fn f(){Ledger::def|}",
    );
    assert!(other.is_empty());
}

#[test]
fn old_numeric_contracts_suggest_declared_event_names() {
    let source = include_str!("../../../compiler/tests/fixtures/legacy/counter.rt")
        .replace("Increment(result)", "Inc|rement(result)");
    let items = complete(&source);
    assert_eq!(labels(&items), ["Increment"]);
}

#[test]
fn a_checked_record_key_appears_in_the_read_clause() {
    let text = include_str!("../../../examples/vault/vault.rt");
    let mut server = ready();
    open(&mut server, text);
    let items = request(
        &mut server,
        "textDocument/completion",
        at(text, "res[account] }"),
    );
    assert_eq!(items[0]["detail"], "persistent Shares[Address]: i128");
}

#[test]
fn a_scalar_storage_name_keeps_its_type_in_old_expressions() {
    let text = include_str!("../../../examples/vault/vault.rt").replacen(
        "old(Supply)",
        "old(Supply).checked_add(1).unwrap()",
        1,
    );
    let mut server = ready();
    open(&mut server, &text);
    let items = request(
        &mut server,
        "textDocument/completion",
        at(&text, "dd(1).unwrap()"),
    );
    assert_eq!(items[0]["labelDetails"]["description"], "Option<i128>");
}

#[test]
fn an_indexed_map_preserves_its_value_type() {
    let items = complete("fn f(k:u32, m:Map<u32,Address>){m[k].req|}");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn bytes_indexing_displays_the_element_type() {
    let value = cursor(
        &mut ready(),
        "fn f(data:Bytes){ let n=data[1]; n| }",
        "textDocument/hover",
    );
    assert!(value["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("primitive.u8"));
}

#[test]
fn sdk_module_paths_show_types_as_well_as_rattle_shorthand() {
    let items = complete("fn f(){ token::Star| }");
    assert!(items.is_empty());
    let types = complete("fn f(){ token::Stell| }");
    assert!(labels(&types).contains(&"StellarAssetClient"));
}

#[test]
fn success_constructors_propagate_their_payload() {
    let ok = complete("fn f(a:Address){Ok(a).unwrap().req|}");
    assert!(labels(&ok).contains(&"require_auth"));
}

#[test]
fn error_constructors_propagate_their_payload() {
    let err = complete("fn f(e:Symbol){Err(e).unwrap_err().to_sy|}");
    assert!(labels(&err).contains(&"to_symbol_val"));
}

#[test]
fn ordinary_associated_calls_keep_the_environment_parameter() {
    let value = cursor(
        &mut ready(),
        "struct C; impl C{fn helper(e: Env,n: u32) -> u32{n} fn f(e:Env){Self::helper(e,|)}}",
        "textDocument/signatureHelp",
    );
    assert_eq!(value["signatures"][0]["parameters"][0]["label"], "e: Env");
}

#[test]
fn mut_destructuring_preserves_the_value_type() {
    let items = complete("fn f(pair: (Address, Symbol)){ let (mut owner,_) = pair; owner.req| }");
    assert!(labels(&items).contains(&"require_auth"));
}

#[test]
fn numeric_vector_literal_infers_the_suffixed_type() {
    let items = complete("fn f(){ vec![1u64,2u64].first_unchecked().checked_a| }");
    assert_eq!(items[0]["labelDetails"]["description"], "Option<u64>");
}

#[test]
fn multi_argument_sdk_keys_preserve_both_arguments_in_proofs() {
    let text = include_str!("../../../compiler/tests/fixtures/sdk_storage.rt").replacen(
        "ensures { persistent[Key::Pair(who, index)] == Some(amount) }",
        "ensures { Pair.has(who, index) }",
        1,
    );
    let mut s = ready();
    let result = open(&mut s, &text);
    assert_eq!(result["diagnostics"], serde_json::json!([]));
    let items = request(
        &mut s,
        "textDocument/completion",
        at(&text, "has(who, index)"),
    );
    let has = items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["label"] == "has")
        .unwrap();
    assert_eq!(has["detail"], "fn has(key1: Address, key2: u32) -> bool");
}
