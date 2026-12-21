use crate::{contract, error, model, rejected};
use rattle_soroban::{compile_unverified, interface};

#[test]
fn a_cloned_environment_and_borrowed_service_refer_to_the_same_host() {
    let proof = model(
        r#"
    #[contractimpl] impl Test {
        pub fn height(e:Env)->u32
            reads {} ensures { result==e.ledger().sequence() }
        {
            let context=e.clone();
            let ledger=(&context).ledger();
            ledger.sequence()
        }
    }"#,
    );
    assert!(proof.contains("height"));
}

#[test]
fn a_short_symbol_may_not_exceed_nine_characters() {
    let msg =
        error(r#"#[contractimpl] impl Test {pub fn f() -> Symbol {symbol_short!("LongerName")}}"#);
    assert!(msg.contains("Symbol::new"));
}

#[test]
fn a_short_symbol_must_be_a_literal() {
    let msg = error("#[contractimpl] impl Test {pub fn f(x:Symbol) -> Symbol {symbol_short!(x)}}");
    assert!(msg.contains("needs a literal"));
}

#[test]
fn unsupported_attribute_options_are_rejected() {
    assert!(
        error("#[contractimpl(export=false)] impl Test {pub fn f() {}}")
            .contains("unsupported Soroban attribute options")
    );
}

#[test]
fn a_discard_pattern_cannot_hide_a_service_handle() {
    assert!(
        error("#[contractimpl] impl Test {pub fn f(e:Env) {let _=e.storage();}}")
            .contains("bind an SDK handle")
    );
}

#[test]
fn service_handles_are_immutable() {
    assert!(
        error("#[contractimpl] impl Test {pub fn f(e:Env) {let mut s=e.storage();}}")
            .contains("immutable, inferred")
    );
}

#[test]
fn service_names_cannot_hide_the_environment() {
    assert!(
        error("#[contractimpl] impl Test {pub fn f(e:Env) {let e=e.ledger();}}")
            .contains("reserved handle name e")
    );
}

#[test]
fn unsupported_sdk_methods_are_not_arbitrary_host_calls() {
    assert!(
        error("#[contractimpl] impl Test {pub fn f(e:Env){ e.ledger().fake(); }}")
            .contains("unsupported SDK method fake")
    );
}

#[test]
fn a_generic_ledger_method_cannot_drop_its_type_arguments() {
    assert!(
        error("#[contractimpl] impl Test {pub fn f(e:Env){ e.ledger().sequence::<u32>(); }}")
            .contains("type arguments are only supported on storage")
    );
}

#[test]
fn a_typed_client_requires_an_environment() {
    assert!(error(
        "#[contractimpl] impl Test {pub fn f(a:Address){ let c=token::Client::new(&a,&a); }}"
    )
    .contains("expected the contract's Env"));
}

#[test]
fn binding_an_unused_client_still_evaluates_its_address() {
    let failure = rejected(
        r#"
        impl Test { fn target(e:&Env,a:Address)->Address { e.storage().instance().set(&1u32,&a); a } }
        #[contractimpl] impl Test { pub fn check(e:Env,a:Address)
            reads {} modifies {}
        { let client=token::StellarAssetClient::new(&e,&Self::target(&e,a)); } }
    "#,
    );
    assert!(failure.contains("modifies"), "{failure}");
}

#[test]
fn a_client_reuses_the_same_target_for_two_invocations() {
    let proof = model(
        r#"
        #[contractclient(name="PriceClient")] trait Quote { fn price(e:Env)->u32; }
        #[contractimpl] impl Test { pub fn ask(e:Env,a:Address)->u32
            reads {} calls { PriceClient::price(a), PriceClient::price(a) }
            ensures { result==response(1) }
        { let client=PriceClient::new(&e,&a); client.price(); client.price() } }
    "#,
    );
    assert!(proof.contains("ask"));
}

#[test]
fn hash_result_can_use_the_sdk_byte_accessor() {
    let source=contract("#[contractimpl] impl Test { pub fn hash(e:Env, data:Bytes)->BytesN<32> {e.crypto().sha256(&data).to_bytes()} }");
    assert!(compile_unverified(&source).is_ok());
}

#[test]
fn a_seed_uses_the_prng_service() {
    let source = contract(
        "#[contractimpl] impl Test { pub fn seed(e:Env, data:Bytes){e.prng().seed(&data);} }",
    );
    assert!(compile_unverified(&source).is_ok());
}

#[test]
fn the_deployer_can_upload_then_replace_code() {
    let source=contract("#[contractimpl] impl Test { pub fn replace(e:Env, code:Bytes){ let d=e.deployer(); let hash=d.upload_contract_wasm(code); d.update_current_contract_wasm(hash); } }");
    compile_unverified(&source).unwrap();
}

#[test]
fn reordered_fields_publish_in_declaration_order() {
    let proof = model(
        r#"
        #[contractevent] struct PaymentSent { #[topic] to:Address, amount:i128 }
        #[contractimpl] impl Test {pub fn f(e:Env, to:Address, amount:i128)
            reads {} emits { PaymentSent(to,amount) }
            {PaymentSent { amount, to }.publish(&e);}
        }"#,
    );
    assert!(proof.contains("frame_f"));
}

#[test]
fn unknown_structs_cannot_publish() {
    assert!(
        error("#[contractimpl] impl Test {pub fn f(e:Env){Missing{}.publish(&e);}}")
            .contains("unknown event Missing")
    );
}

#[test]
fn missing_fields_are_rejected_before_publication() {
    let msg=error("#[contractevent] struct Paid {x:u32} #[contractimpl] impl Test {pub fn f(e:Env){Paid{}.publish(&e);}}");
    assert!(msg.contains("every field"));
}

#[test]
fn duplicated_event_fields_are_rejected_before_publication() {
    let msg=error("#[contractevent] struct Paid {x:u32,y:u32} #[contractimpl] impl Test {pub fn f(e:Env){ Paid{x:1,x:2}.publish(&e); }}");
    assert!(msg.contains("duplicate Paid field x"));
}

#[test]
fn a_misspelled_event_field_names_the_actual_field() {
    let msg=error("#[contractevent] struct Paid {x:u32} #[contractimpl] impl Test {pub fn f(e:Env){ Paid{y:1}.publish(&e); }}");
    assert!(msg.contains("unknown Paid field y"));
}

#[test]
fn a_publisher_must_receive_the_environment() {
    let msg=error("#[contractevent] struct Paid {x:u32} #[contractimpl] impl Test {pub fn f(e:Env){ Paid{x:1}.publish(&1); }}");
    assert!(msg.contains("expected the contract's Env"));
}

#[test]
fn mutable_vectors_keep_earlier_clones_unchanged() {
    let source = contract(
        r#"
        #[contractimpl] impl Test {
            pub fn edit(e:Env)->(Vec<u32>,Vec<u32>){
                let mut v=vec![&e,1u32,2u32];
                let original=v.clone();
                v.push_front(0);
                v.push_back(3);
                v.insert(1,7);
                v.set(0,4);
                v.append(&original);
                v.remove(2);
                v.remove_unchecked(1);
                (original,v)
            }
        }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(interface(&wasm, "TestApi")
        .unwrap()
        .source
        .contains("Vec<u32>"));
}

#[test]
fn mutable_maps_support_present_and_missing_keys() {
    let source = contract(
        r#"
        #[contractimpl] impl Test {
            pub fn edit(e:Env)->Map<u32,bool> {
                let mut m=map![&e,(1,true),(2,false)];
                m.set(3,true);
                m.remove(5);
                m.remove_unchecked(1);
                m
            }
        }"#,
    );
    compile_unverified(&source).unwrap();
}

#[test]
fn mutable_byte_buffers_use_the_low_eight_bits_of_a_cast() {
    let source = contract(
        r#"
        #[contractimpl] impl Test {
            pub fn edit(e:Env,n:u32)->Bytes {
                let mut b=Bytes::new(&e);
                b.push_back(n as u8);
                b.insert(0,1);
                b.remove(3);
                b
            }
        }"#,
    );
    compile_unverified(&source).unwrap();
}

#[test]
fn immutable_locals_cannot_be_mutated() {
    let msg = error(
        "#[contractimpl] impl Test { pub fn edit(e:Env) { let v=vec![&e,1]; v.push_back(2); }}",
    );
    assert!(msg.contains("let mut v"));
}

#[test]
fn remove_must_be_used_as_a_statement() {
    let msg=error("#[contractimpl] impl Test { pub fn edit(e:Env) { let mut v=vec![&e,1]; let x=v.remove(0); }}");
    assert!(msg.contains("use remove as a statement"));
}

#[test]
fn assert_with_error_requires_all_three_sdk_arguments() {
    let msg = error("#[contractimpl] impl Test { pub fn f(e:Env){assert_with_error!(&e,true);} }");
    assert!(msg.contains("assert_with_error!(&env, condition, error)"));
}

#[test]
fn checked_narrowing_can_be_unwrapped_after_widening() {
    let proof = model(
        r#"
        #[contractimpl] impl Test {pub fn round_trip(e:Env,x:i128)->i128
          reads {} ensures { result==x }
        {I256::from_i128(&e,x).to_i128().unwrap()}}"#,
    );
    assert!(proof.contains("round_trip"));
}

#[test]
fn a_bound_client_rejects_undeclared_methods() {
    let msg = error(
        r#"#[contractclient(name="Wallet")] trait TokenApi { fn pay(); } #[contractimpl] impl Test { pub fn f(e:Env,a:Address){Wallet::new(&e,&a).burn();} }"#,
    );
    assert!(msg.contains("unknown function Wallet::burn"), "{msg}");
}

#[test]
fn an_unsigned_word_can_be_widened_without_being_a_literal() {
    let source = contract(
        "#[contractimpl] impl Test {pub fn widen(e:Env,n:u32)->U256{U256::from_u32(&e,n)}}",
    );
    compile_unverified(&source).unwrap();
}

#[test]
fn a_fixed_width_array_supports_indexed_writes_to_a_mutable_local() {
    let source=contract("#[contractimpl] impl Test {pub fn change(v:BytesN<16>)->BytesN<16> {let mut b=v; b.set(0,9); b}}");
    compile_unverified(&source).unwrap();
}

#[test]
fn a_digest_can_be_converted_to_fixed_bytes_from_keccak() {
    let source=contract("#[contractimpl] impl Test {pub fn digest(e:Env,input:Bytes)->BytesN<32>{ e.crypto().keccak256(&input).to_bytes() }}");
    compile_unverified(&source).unwrap();
}

#[test]
fn an_environment_argument_is_accepted_for_xdr_serialization() {
    let proof=model("#[contractimpl] impl Test { pub fn encode(e:Env,a:u32)->Bytes ensures {result==a.to_xdr(&e)} {a.to_xdr(&e)}}");
    assert!(proof.contains("encode"));
}

#[test]
fn an_address_can_be_erased_with_into_val() {
    let source =
        contract("#[contractimpl] impl Test {pub fn erase(e:Env,a:Address)->Val{a.into_val(&e)}}");
    compile_unverified(&source).unwrap();
}

#[test]
fn a_dynamic_invocation_keeps_its_destination_and_arguments() {
    let proof=model("#[contractimpl] impl Test { pub fn call(e:Env,a:Address,m:Symbol,v:Vec<Val>)->Val calls {e.invoke_contract(&a,&m,v)} { e.invoke_contract(&a,&m,v) }}");
    assert!(proof.contains("n_calls"));
}

#[test]
fn the_fallible_dynamic_client_reports_success() {
    let proof=model("#[contractimpl] impl Test { pub fn call(e:Env,a:Address,m:Symbol,v:Vec<Val>)->bool calls {e.try_invoke_contract(&a,&m,v)} { e.try_invoke_contract(&a,&m,v).is_ok() }}");
    assert!(proof.contains("n_calls"));
}

#[test]
fn current_contract_authorization_uses_the_supplied_entries() {
    let proof=model("#[contractimpl] impl Test { pub fn allow(e:Env,v:Vec<Val>) authorizes {e.authorize_as_current_contract(v)} { e.authorize_as_current_contract(v); }}");
    assert!(proof.contains("authorizes"));
}

#[test]
fn delegated_signer_lookup_returns_addresses() {
    let source=contract("#[contractimpl] impl Test { pub fn list(e:Env)->Vec<Address> {e.get_delegated_signers()} }");
    compile_unverified(&source).unwrap();
}

#[test]
fn delegation_requires_the_correct_signer() {
    let proof=model("#[contractimpl] impl Test { pub fn allow(e:Env,who:Address) authorizes {e.delegate_auth(who)} {e.delegate_auth(&who);} }");
    assert!(proof.contains("authorizes"));
}

#[test]
fn recovery_uses_the_crypto_service() {
    let source=contract("#[contractimpl] impl Test { pub fn signer(e:Env,msg:Bytes,sig:BytesN<64>,rec:u32)->BytesN<65>{e.crypto().secp256k1_recover(&e.crypto().keccak256(&msg),&sig,rec)} }");
    compile_unverified(&source).unwrap();
}

#[test]
fn an_upgrade_requires_an_executable_descriptor() {
    let msg=error("#[contractimpl] impl Test {pub fn f(e:Env,h:BytesN<32>){ e.deployer().update_current_contract(h); }}");
    assert!(msg.contains("supply a ContractExecutable"), "{msg}");
}

#[test]
fn an_unknown_executable_variant_is_rejected() {
    let msg=error("#[contractimpl] impl Test {pub fn f(e:Env){ e.deployer().update_current_contract(Executable::Other(9)); }}");
    assert!(
        msg.contains("unknown executable variant Executable::Other"),
        "{msg}"
    );
}

#[test]
fn the_upgrade_cannot_take_a_truncated_wasm_hash() {
    let msg=error("#[contractimpl] impl Test {pub fn f(e:Env,h:BytesN<16>){ e.deployer().update_current_contract(ContractExecutable::Wasm(h)); }}");
    assert!(msg.contains("expected BytesN(32)"), "{msg}");
}

#[test]
fn an_external_reference_needs_a_literal_descriptor() {
    let msg=error("#[contractimpl] impl Test {pub fn f(e:Env,a:Address){ e.deployer().update_current_contract(ContractExecutable::ExternalRef(a)); }}");
    assert!(msg.contains("provide ContractExecutableRef"), "{msg}");
}

#[test]
fn both_fields_are_required_when_subscribing() {
    let msg=error("#[contractimpl] impl Test {pub fn f(e:Env,owner:Address){e.deployer().update_current_contract(ContractExecutable::ExternalRef(ContractExecutableRef{owner}));}}");
    assert!(msg.contains("provide ContractExecutableRef"), "{msg}");
}

#[test]
fn a_subscriber_cannot_supply_a_second_owner_instead_of_a_tag() {
    let msg=error("#[contractimpl] impl Test {pub fn f(e:Env,owner:Address){e.deployer().update_current_contract(ContractExecutable::ExternalRef(ContractExecutableRef{owner,owner}));}}");
    assert!(msg.contains("one owner and one tag"), "{msg}");
}

#[test]
fn a_rule_for_a_different_publisher_does_not_authorize_the_change() {
    let msg = rejected(
        r#"
        #[contractimpl] impl Test {
            pub fn follow(e:Env,other:Address,owner:Address,tag:String)
              uses { e.deployer().update_current_contract(ContractExecutable::ExternalRef(ContractExecutableRef {owner:other,tag})) }
            { e.deployer().update_current_contract(ContractExecutable::ExternalRef(ContractExecutableRef{owner,tag})); }
        }"#,
    );
    assert!(msg.contains("uses"), "{msg}");
}

#[test]
fn a_client_result_is_unwrapped_by_the_normal_sdk_method() {
    let proof = model(
        r#"
        #[contracterror] #[repr(u32)] enum Status { Paused = 4 }
        #[contractclient(name="ScoreClient")] trait Score { fn attempt(e:Env)->Result<u32, Status>; }
        #[contractimpl] impl Test { pub fn ask(e:Env,a:Address)->u32
            calls { ScoreClient::new(&e,&a).attempt() }
            ensures { result == response(0) }
        { ScoreClient::new(&e,&a).attempt() } }
    "#,
    );
    assert!(proof.contains("ask"));
}

#[test]
fn a_client_distinguishes_incompatible_values_from_contract_errors() {
    let source = contract(
        r#"
        #[contracterror] #[repr(u32)] enum Status { Paused = 4 }
        #[contractclient(name="Client")] trait Score { fn attempt(e:Env)->Result<u32, Status>; }
        #[contractimpl] impl Test { pub fn ask(e:Env,a:Address)->u32 {
            match Client::new(&e,&a).try_attempt() {
                Ok(Ok(n)) => n,
                Ok(Err(_)) => 99,
                Err(Ok(Status::Paused)) => 4,
                Err(Err(InvokeError::Contract(code))) => code,
                Err(Err(InvokeError::Abort)) => 42,
            }
        }}
    "#,
    );
    compile_unverified(&source).unwrap();
}

#[test]
fn partial_nested_matches_cannot_claim_that_all_cases_are_covered() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn classify(e:Env,a:Address,n:Symbol,v:Vec<Val>)->u32{
        match e.try_invoke_contract::<u32,Error>(&a,&n,v) { Ok(Ok(x))=>x, Err(_)=>0 }
    }}",
    );
    assert!(msg.contains("non-exhaustive"), "{msg}");
}

#[test]
fn matching_some_before_none_checks_the_outer_discriminant_first() {
    let source = contract(
        "#[contractimpl] impl Test {pub fn classify(x:Option<bool>)->u32{
        match x { Some(true)=>1, Some(false)=>2, None=>3 }
    }}",
    );
    compile_unverified(&source).unwrap();
}

#[test]
fn a_wildcard_payload_makes_a_later_nested_arm_unreachable() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn classify(x:Option<bool>)->u32{
        match x { Some(_)=>1, Some(false)=>2, None=>3 }
    }}",
    );
    assert!(msg.contains("duplicate match arm"), "{msg}");
}

#[test]
fn typed_contract_errors_have_a_recoverable_conversion() {
    let source = contract(
        "#[contracterror] #[repr(u32)] enum Status { Paused=4 }
    #[contractimpl] impl Test {pub fn known(e:Env,a:Address,n:Symbol,v:Vec<Val>)->bool{
        match e.try_invoke_contract::<u32,Status>(&a,&n,v) { Err(inner)=>inner.is_ok(), _=>false }
    }}",
    );
    compile_unverified(&source).unwrap();
}

#[test]
fn debug_assert_cannot_supply_evidence_to_the_verifier() {
    let msg = rejected("#[contractimpl] impl Test {pub fn f(n:u32)->u32 ensures {result > 0} {debug_assert!(n>0);n}}");
    assert!(msg.contains("ensures"), "{msg}");
}

#[test]
fn disabled_debug_code_still_has_to_type_check() {
    let msg = error("#[contractimpl] impl Test {pub fn f(n:u32){ debug_assert!(n); }}");
    assert!(msg.contains("Bool"), "{msg}");
}

#[test]
fn a_debug_log_needs_the_environment() {
    let msg = error(r#"#[contractimpl] impl Test {pub fn f(){ log!(9, "value"); }}"#);
    assert!(msg.contains("expected the contract's Env"), "{msg}");
}

#[test]
fn a_log_format_is_a_literal() {
    let msg = error("#[contractimpl] impl Test {pub fn f(e:Env,n:u32){ log!(&e,n); }}");
    assert!(msg.contains("literal message"), "{msg}");
}

#[test]
fn a_log_cannot_use_an_undefined_variable() {
    let msg = error(r#"#[contractimpl] impl Test {pub fn f(e:Env){ log!(&e,"{}",absent); }}"#);
    assert!(msg.contains("absent"), "{msg}");
}

#[test]
fn an_empty_panic_is_an_unconditional_trap() {
    let source = contract("#[contractimpl] impl Test {pub fn stop()->u32 {panic!()}}");
    compile_unverified(&source).unwrap();
}

#[test]
fn an_assertion_cannot_evaluate_unimplemented_format_arguments() {
    let msg = error(
        r#"#[contractimpl] impl Test {pub fn f(n:u32) { assert_eq!(n,4,"expected {}",4); }}"#,
    );
    assert!(msg.contains("assert_eq!"), "{msg}");
}

#[test]
fn pattern_checks_reject_a_missing_pattern() {
    let msg = error("#[contractimpl] impl Test {pub fn f(n:u32)->bool { matches!(n,) }}");
    assert!(msg.contains("matches!"), "{msg}");
}

#[test]
fn matching_an_optional_literal_distinguishes_zero_and_absence() {
    let proof = model(
        "#[contractimpl] impl Test {pub fn f(n:Option<u32>)->bool
        ensures {result == (n == Some(0))}
        {matches!(n,Some(0),)}
    }",
    );
    assert!(proof.contains("f"));
}

#[test]
fn the_verifier_rejects_treating_none_as_a_present_zero() {
    let msg = rejected(
        "#[contractimpl] impl Test {pub fn f(n:Option<u32>)->bool
        ensures {result == (n == Some(0))}
        {n.unwrap_or(0) == 0}
    }",
    );
    assert!(msg.contains("ensures"), "{msg}");
}

#[test]
fn a_debug_assert_message_must_be_literal() {
    let msg = error("#[contractimpl] impl Test {pub fn f(n:u32){ debug_assert!(true,n); }}");
    assert!(msg.contains("literal message"), "{msg}");
}

#[test]
fn the_standard_token_client_cannot_call_issuer_only_methods() {
    let msg = error(
        "#[contractimpl] impl Test { pub fn f(e:Env,a:Address,owner:Address) {
        token::TokenClient::new(&e,&a).mint(&owner,&10);
    }}",
    );
    assert!(msg.contains("StellarAssetClient"), "{msg}");
}

#[test]
fn unknown_sdk_token_imports_are_not_accepted_as_clients() {
    let msg = error("use soroban_sdk::token::Fake; #[contractimpl] impl Test{ pub fn f(){} }");
    assert!(msg.contains("expected a function"), "{msg}");
}

#[test]
fn a_non_unit_payload_cannot_be_matched_as_unit() {
    let msg =
        error("#[contractimpl] impl Test{ pub fn f(n:Option<u32>)->bool {matches!(n,Some(()))} }");
    assert!(msg.contains("expected a variant binding"), "{msg}");
}

#[test]
fn a_left_literal_uses_the_width_of_the_right_operand_in_an_assertion() {
    let src = contract("#[contractimpl] impl Test{ pub fn f(n:u128){assert_eq!(0,n);} }");
    compile_unverified(&src).unwrap();
}

#[test]
fn a_struct_cannot_be_matched_as_an_enum_case() {
    let msg = error(
        "
        #[contracttype] struct Item { enabled:bool }
        #[contractimpl] impl Test { pub fn f(x:Item)->bool{matches!(x,Other::Yes)} }
    ",
    );
    assert!(msg.contains("pattern does not match"), "{msg}");
}

#[test]
fn a_partial_match_in_a_multi_field_variant_requires_explicit_bindings() {
    let msg = error(
        "
        #[contracttype] enum Key { Pair(u32,u32), Single(u32) }
        #[contractimpl] impl Test {
            pub fn f(x:Key)->bool { matches!(x,Key::Pair(7,_)) }
        }
    ",
    );
    assert!(msg.contains("expected a variant binding"), "{msg}");
}

#[test]
fn a_nested_option_pattern_distinguishes_none_from_a_payload() {
    let src = contract(
        "
        #[contracttype] enum Key { Entry(Option<u32>), Empty }
        #[contractimpl] impl Test {
            pub fn f(x:Key)->bool { matches!(x,Key::Entry(None)) }
        }
    ",
    );
    compile_unverified(&src).unwrap();
}

#[test]
fn token_imports_cannot_alias_an_unrelated_client() {
    let msg = error(
        "use soroban_sdk::token::Other as TokenClient; #[contractimpl] impl Test{ pub fn f(){} }",
    );
    assert!(msg.contains("expected a function"), "{msg}");
}

#[test]
fn an_unqualified_curve_import_cannot_bypass_the_service_check() {
    let msg = error("use soroban_sdk::crypto::bn254::*; #[contractimpl] impl Test{ pub fn f(){} }");
    assert!(msg.contains("expected a function"), "{msg}");
}

#[test]
fn tuple_authorization_arguments_match_the_equivalent_vector() {
    model(
        r#"
    #[contractimpl] impl Test {
        pub fn pay(e: Env, owner: Address, asset: Address, n: i128)
            requires_auth { owner.require_auth_for_args(vec![&e, asset.clone().into_val(&e), n.into_val(&e)]) }
        { owner.require_auth_for_args((asset, n).into_val(&e)); }
    }"#,
    );
}

#[test]
fn a_bound_tuple_of_arguments_is_evaluated_once_in_order() {
    model(
        r#"
    #[contractimpl] impl Test {
        pub fn pay(e: Env, owner: Address, n: i128)
            requires_auth { owner.require_auth_for_args((owner.clone(),n).into_val(&e)) }
        { let args = (owner.clone(), n); owner.require_auth_for_args(args.into_val(&e)); }
    }"#,
    );
}

#[test]
fn tuple_authorization_cannot_swap_the_signed_arguments() {
    rejected(
        r#"
    #[contractimpl] impl Test {
        pub fn pay(e: Env, owner: Address, x: i128, y: i128)
            requires_auth { owner.require_auth_for_args((x,y).into_val(&e)) }
        { owner.require_auth_for_args((y,x).into_val(&e)); }
    }"#,
    );
}

#[test]
fn a_client_can_shadow_the_address_saved_in_its_constructor() {
    model("#[contractimpl] impl Test {pub fn get(e:Env, issuer:Address, user:Address) -> i128 calls {token::TokenClient::new(&e, &issuer).balance(&user)} {let issuer=token::TokenClient::new(&e, &issuer); issuer.balance(&user)} }");
}

#[test]
fn an_address_shadowed_by_a_handle_cannot_be_reused_as_an_address() {
    let why = error("#[contractimpl] impl Test {pub fn get(e:Env, issuer:Address) -> Address {let issuer=token::TokenClient::new(&e, &issuer); issuer} }");
    assert!(why.contains("issuer"), "{why}");
}

#[test]
fn a_tuple_is_not_a_vector_of_arbitrary_typed_elements() {
    assert!(error(
        "#[contractimpl] impl Test {pub fn convert(e:Env)->Vec<u32> {(1u32,2u32).into_val(&e)} }"
    )
    .contains("Vec"));
}

#[test]
fn the_transfer_arguments_match_an_independently_declared_signature() {
    model(
        r#"
    use soroban_sdk::token::TokenArgs;
    #[contractimpl] impl Test {
        pub fn sign(e:Env, from:Address, to:MuxedAddress, amount:i128)
            requires_auth { from.require_auth_for_args((from.clone(),to.clone(),amount).into_val(&e)) }
        {
            from.require_auth_for_args(TokenArgs::transfer(&from,&to,&amount).into_val(&e));
        }
    }"#,
    );
}

#[test]
fn reversing_the_spender_and_sender_cannot_prove_a_transfer() {
    rejected(
        r#"
    #[contractimpl] impl Test {
        pub fn sign(e:Env, spender:Address, from:Address, to:Address, amount:i128)
            requires_auth { spender.require_auth_for_args((spender.clone(),from.clone(),to.clone(),amount).into_val(&e)) }
        {
            let payment = token::TokenArgs::transfer_from(&from,&spender,&to,&amount);
            spender.require_auth_for_args(payment.into_val(&e));
        }
    }"#,
    );
}

#[test]
fn a_generic_token_has_no_clawback_arguments() {
    let msg = error("#[contractimpl] impl Test {pub fn f(a:Address){let _ = token::TokenArgs::clawback(&a,&1);}}");
    assert!(msg.contains("TokenArgs"), "{msg}");
    assert!(msg.contains("StellarAssetArgs"), "{msg}");
}

#[test]
fn token_arguments_enforce_the_live_until_ledger_type() {
    let msg = error("#[contractimpl] impl Test {pub fn f(a:Address){let _ = token::StellarAssetArgs::approve(&a,&a,&1,&1u64);}}");
    assert!(msg.contains("U32"), "{msg}");
}

#[test]
fn converting_an_empty_argument_list_preserves_the_receivers_authorization() {
    model(
        r#"
    #[contractimpl] impl Test {
        pub fn sign(e: Env, from: Address) -> Vec<Val>
            requires_auth { from }
            ensures { result.len() == 0 }
        { from.require_auth().into_val(&e) }
    }"#,
    );
}

#[test]
fn a_boxed_boolean_is_still_a_boolean() {
    model(
        r#"
    #[contractimpl] impl Test {
        pub fn is_set(e: Env, flag: bool) -> bool
            reads {}
            ensures { result == flag }
        {
            let value: Val = flag.into_val(&e);
            value.is_true()
        }
    }"#,
    );
}

#[test]
fn converting_a_tuple_does_not_let_a_local_sdk_result_escape() {
    let err = error("#[contractimpl] impl Test {pub fn encode(e: Env,v:Vec<u32>)->Vec<Val>{ let args = (v.try_first(), 7u32); args.into_val(&e) }}");
    assert!(err.contains("local SDK result"), "{err}");
}

#[test]
fn a_tuple_parameter_keeps_its_field_types_when_converted_to_arguments() {
    model(
        r#"
    #[contractimpl] impl Test {
        pub fn encode(e: Env, args: (u32, bool)) -> Vec<Val>
            reads {}
            ensures { result == vec![&e, args.0.into_val(&e), args.1.into_val(&e)] }
        { args.into_val(&e) }
    }"#,
    );
}
