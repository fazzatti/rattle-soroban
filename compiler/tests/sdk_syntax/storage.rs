use crate::{contract, error, model, rejected};
use rattle_soroban::{compile_unverified, interface};

#[test]
fn a_symbol_and_an_enum_with_the_same_spelling_are_different_ledger_keys() {
    let proof = model(
        r#"
        const PLAIN:Symbol=symbol_short!("Count");
        #[contracttype] enum Key { Count }
        #[contractimpl] impl Test {
            pub fn put(env:Env)
                modifies { instance[PLAIN], instance[Key::Count] }
                ensures { instance[PLAIN]==Some(1) && instance[Key::Count]==Some(2) }
            {
                let state=env.storage().instance();
                state.set(&PLAIN,&1u32);
                state.set(&Key::Count,&2u32);
            }
        }"#,
    );
    assert!(proof.contains("fn claim_put_"), "{proof}");
}

#[test]
fn aliasing_unit_variants_share_a_single_value() {
    let proof = model(
        r#"
        #[contracttype] enum A { Count } #[contracttype] enum B { Count }
        #[contractimpl] impl Test {
            pub fn put(env:Env,x:u32) -> u32
                modifies { instance[A::Count] }
                ensures { instance[B::Count]==Some(x) && result==x }
            {
                env.storage().instance().set(&A::Count,&x);
                env.storage().instance().get(&B::Count).unwrap()
            }
        }"#,
    );
    assert!(proof.contains("put"));
}

#[test]
fn an_immutable_variant_key_uses_its_saved_payload() {
    let proof = model(
        r#"
        #[contracttype] enum DataKey { Balance(Address), Pair(Address,u32) }
        #[contractimpl] impl Test {
          pub fn debit(ctx:Env,owner:Address,amount:i128)
            reads {persistent[DataKey::Balance(owner)]}
            modifies {persistent[DataKey::Balance(owner)], temporary[DataKey::Pair(owner,3)]}
            ensures {persistent[DataKey::Balance(owner)]==Some(old(persistent[DataKey::Balance(owner)]).unwrap_or(0)-amount)}
            ensures {temporary[DataKey::Pair(owner,3)]==Some(amount)}
          {
            let storage=ctx.storage();
            let balance=DataKey::Balance(owner.clone());
            let original=balance.clone();
            let amount_before=storage.persistent().get::<_,i128>(&original).unwrap_or(0);
            storage.persistent().set(&balance,&(amount_before-amount));
            let k=DataKey::Pair(owner,3);
            storage.temporary().set(&k,&amount);
          }
        }"#,
    );
    assert!(proof.contains("debit"));
}

#[test]
fn typed_get_supports_a_value_before_its_first_write() {
    let proof = model(
        r#"#[contractimpl] impl Test{
        pub fn fetch(e:Env,key:Address)->Option<i128>
          reads {persistent[key]} ensures {result==old(persistent[key])}
        {e.storage().persistent().get::<_,i128>(&key)}
    }"#,
    );
    assert!(proof.contains("fetch"));
}

#[test]
fn a_later_write_resolves_an_earlier_unannotated_get() {
    let proof = model(
        r#"#[contractimpl] impl Test{
        pub fn owner(e:Env)->bool reads {instance[symbol_short!("owner")]}
          ensures {result == instance[symbol_short!("owner")].is_some()}
        {let s=e.storage().instance(); let owner=s.get(&symbol_short!("owner")); owner.is_some()}
        pub fn save(e:Env,address:Address) modifies {instance[symbol_short!("owner")]}
        { e.storage().instance().set(&symbol_short!("owner"),&address); }
    }"#,
    );
    assert!(proof.contains("owner"));
}

#[test]
fn a_missing_entry_stays_distinct_from_a_stored_zero() {
    let proof = model(
        r#"#[contractimpl] impl Test{
        pub fn clear(env:Env,x:u32) -> bool
            reads {temporary[x]} modifies {temporary[x]}
            ensures {result && temporary[x].is_none()}
        {
            let temp=env.storage().temporary();
            temp.set(&x,&0u32);
            let present:Option<u32>=temp.get(&x);
            temp.remove(&x);
            present==Some(0) && !temp.has(&x)
        }
    }"#,
    );
    assert!(proof.contains("clear"));
}

#[test]
fn a_scalar_used_across_three_domains_has_independent_types() {
    let proof = model(
        r#"const K:Symbol=symbol_short!("gate");
        #[contractimpl] impl Test{
            pub fn write(env:Env,who:Address)
              modifies {instance[K],persistent[K],temporary[K]}
              ensures {instance[K]==Some(who) && persistent[K]==Some(1) && temporary[K]==Some(false)}
            {
                let key=K;
                env.storage().instance().set(&key,&who);
                env.storage().persistent().set(&key,&1u32);
                env.storage().temporary().set(&key,&false);
            }
        }"#,
    );
    assert!(proof.contains("write"));
}

#[test]
fn an_ambiguous_wire_label_requires_an_explicit_domain() {
    let msg = error(
        r#"const K:Symbol=symbol_short!("Balance");
        #[contractimpl] impl Test{
            pub fn write(e:Env) modifies { Balance }{
                e.storage().temporary().set(&K,&true);
                e.storage().instance().set(&K,&2);
            }
        }"#,
    );
    assert!(msg.contains("unknown storage Balance"), "{msg}");
}

#[test]
fn a_false_claim_over_absent_storage_is_rejected() {
    let failure = rejected(
        r#"const KEY:Symbol=symbol_short!("Votes");
        #[contractimpl] impl Test{
            pub fn read(e:Env)->u32 ensures {instance[KEY]==Some(result)}
            {e.storage().instance().get(&KEY).unwrap_or(0)}
        }"#,
    );
    assert!(failure.contains("Initial Votes"), "{failure}");
    assert!(failure.contains("0 (absent)"), "{failure}");
}

#[test]
fn a_mismatched_arm_of_a_composite_frame_is_rejected() {
    let msg = rejected(
        r#"#[contracttype] enum Key{Allowance(Address,Address)}
        #[contractimpl] impl Test{
            pub fn allow(e:Env,a:Address,b:Address)
             modifies {persistent[Key::Allowance(a,b)]}
            {e.storage().persistent().set(&Key::Allowance(b,a),&20i128);}
        }"#,
    );
    assert!(msg.contains("modifies"), "{msg}");
    assert!(msg.contains("Unexpected write"), "{msg}");
}

#[test]
fn the_wrong_domain_is_still_an_extra_read() {
    let msg = rejected(
        r#"const K:Symbol=symbol_short!("Limit");
        #[contractimpl] impl Test{
            pub fn check(e:Env)->bool reads {persistent[K]}
            {e.storage().temporary().has(&K)}
        }"#,
    );
    assert!(
        msg.contains("Unexpected read of 'temporary[Limit]'"),
        "{msg}"
    );
}

#[test]
fn evaluation_of_a_fallback_must_happen_after_the_read_even_if_present() {
    let proof = model(
        r#"const KEY:Symbol=symbol_short!("key");
        #[contractimpl] impl Test {
            pub fn test(e:Env)->u32 reads {instance[KEY]} modifies {instance[KEY]}
                ensures {result==1 && instance[KEY]==Some(2)}
            {
                let state=e.storage().instance();
                state.set(&KEY,&1u32);
                state.get(&KEY).unwrap_or({state.set(&KEY,&2u32);3})
            }
        }"#,
    );
    assert!(proof.contains("test"));
}

#[test]
fn lookup_of_an_unknown_val_does_not_use_void_as_some() {
    let source = contract(
        r#"#[contractimpl] impl Test {
        pub fn load(e:Env,k:u32)->Val { e.storage().persistent().get::<_,Val>(&k).unwrap() }
    }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
}

#[test]
fn empty_sdk_vectors_can_be_storage_defaults() {
    let proof = model(
        r#"#[contractimpl] impl Test {
        pub fn len(e:Env,k:u32)->u32 reads {temporary[k]}
        { e.storage().temporary().get::<_,Vec<Address>>(&k).unwrap_or(Vec::new(&e)).len() }
    }"#,
    );
    assert!(proof.contains("len"));
}

#[test]
fn storage_only_keys_do_not_leak_into_the_public_interface() {
    let source = contract(
        r#"#[contracttype] enum Key { Count }
        #[contractimpl] impl Test { pub fn exists(env:Env)->bool {env.storage().instance().has(&Key::Count)} }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(!interface(&wasm, "Reader")
        .unwrap()
        .source
        .contains("enum Key"));
}

#[test]
fn a_key_enum_shared_with_public_fields_is_exported() {
    let source = contract(
        r#"#[contracttype] enum Key { Count }
        #[contracttype] struct Receipt { nested:Option<Vec<Key>>, types:Map<Key,u32> }
        #[contractimpl] impl Test {
            pub fn exists(env:Env)->bool {env.storage().instance().has(&Key::Count)}
            pub fn echo(r:Receipt)->Receipt {r}
        }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(interface(&wasm, "Reader")
        .unwrap()
        .source
        .contains("enum Key"));
}

#[test]
fn direct_keys_and_embedded_payloads_are_not_interchangeable() {
    let msg = rejected(
        r#"#[contracttype] enum Key{ Balance(Address) }
        #[contractimpl] impl Test {
            pub fn write(e:Env,a:Address)
                modifies {persistent[Key::Balance(a)]}
            {e.storage().persistent().set(&a,&17);}
        }"#,
    );
    assert!(msg.contains("modifies"), "{msg}");
}

#[test]
fn conflicting_value_types_cannot_alias_through_two_enums() {
    let msg = error(
        r#"#[contracttype] enum A{Votes(Address)} #[contracttype] enum B{Votes(Address)}
        #[contractimpl] impl Test{pub fn set(e:Env,a:Address){
         let s=e.storage().persistent();
         s.set(&A::Votes(a),&true);
         let _:Option<u32>=s.get(&B::Votes(a));
        }}"#,
    );
    assert!(msg.contains("stores Bool"), "{msg}");
}

#[test]
fn conflicting_payloads_on_the_same_tag_are_rejected() {
    let msg = error(
        r#"#[contracttype] enum A { P(u32) } #[contracttype] enum B { P(i32) }
        #[contractimpl] impl Test{pub fn put(env:Env){
            env.storage().persistent().set(&A::P(0),&7);
            env.storage().persistent().set(&B::P(0),&8);
        }}"#,
    );
    assert!(msg.contains("conflicting key types"), "{msg}");
}

#[test]
fn a_dynamic_symbol_may_alias_a_literal_even_when_the_literal_appears_first() {
    let message = rejected(
        r#"const N:Symbol = symbol_short!("N");
        #[contractimpl] impl Test {
          pub fn save(e:Env, key:Symbol)
            modifies { persistent[N], persistent[key] }
            ensures { persistent[N] == Some(1) }
          {
            e.storage().persistent().set(&N, &1u32);
            e.storage().persistent().set(&key, &2u32);
          }
        }"#,
    );
    assert!(message.contains("Verification failed"), "{message}");
}

#[test]
fn a_symbol_guard_can_prove_that_writes_do_not_overlap() {
    let s = r#"const N:Symbol=symbol_short!("N");
        #[contractimpl] impl Test {
          pub fn save(e:Env,key:Symbol)
            requires { key != N }
            modifies { persistent[key], persistent[N] }
            ensures { persistent[N] == Some(1) && persistent[key] == Some(2) }
          {
            e.storage().persistent().set(&N, &1u32);
            e.storage().persistent().set(&key, &2u32);
          }
        }"#;
    assert!(model(s).contains("save"));
}

#[test]
fn a_dynamic_symbol_cannot_share_a_domain_with_incompatible_symbol_payloads() {
    let s = r#"#[contractimpl] impl Test {
        pub fn put(e:Env){e.storage().temporary().set(&symbol_short!("X"),&true);}
        pub fn write(e:Env,k:Symbol){e.storage().temporary().set(&k,&1u64);}
    }"#;
    assert!(error(s).contains("expected Bool, got U64"));
}

#[test]
fn a_raw_val_key_cannot_hide_an_alias_with_a_typed_key() {
    let s = r#"#[contractimpl] impl Test {
        pub fn put(e:Env,k:Val){
            e.storage().instance().set(&k,&true);
            e.storage().instance().set(&1u32,&true);
        }
    }"#;
    assert!(error(s).contains("dynamic Val"));
}

#[test]
fn a_static_slot_cannot_alias_an_sdk_key() {
    let msg = error(
        r#"#[instance] static Votes:u32; #[contractimpl] impl Test{pub fn put(e:Env){e.storage().instance().set(&symbol_short!("Votes"),&2);}}"#,
    );
    assert!(msg.contains("either SDK storage or static"), "{msg}");
}

#[test]
fn a_get_without_type_evidence_explains_the_annotation() {
    let msg = error(
        "#[contractimpl] impl Test{pub fn get(e:Env){let unknown=e.storage().instance().get(&1);}}",
    );
    assert!(msg.contains("get::<_, T>"), "{msg}");
}

#[test]
fn an_unwrap_without_type_evidence_explains_the_annotation() {
    let msg=error("#[contractimpl] impl Test{pub fn get(e:Env){let unknown=e.storage().instance().get(&1).unwrap();}}");
    assert!(msg.contains("get::<_, T>"), "{msg}");
}

#[test]
fn a_wrong_number_of_storage_type_arguments_is_diagnosed() {
    let msg=error("#[contractimpl] impl Test{pub fn get(e:Env){let v=e.storage().instance().get::<u32>(&1);}}");
    assert!(msg.contains("get::<_, ValueType>"), "{msg}");
}

#[test]
fn storage_operations_require_a_key() {
    let msg = error("#[contractimpl] impl Test{pub fn put(e:Env){e.storage().temporary().set();}}");
    assert!(msg.contains("needs a key"), "{msg}");
}

#[test]
fn temporary_storage_cannot_use_the_persistent_ttl_limits() {
    let msg=error("#[contractimpl] impl Test{pub fn extend(e:Env){e.storage().temporary().extend_ttl_with_limits(&2,1,2,3);}}");
    assert!(msg.contains("unsupported storage operation"), "{msg}");
}

#[test]
fn a_key_used_in_a_public_map_value_remains_in_the_specification() {
    let source=contract("#[contracttype] enum Key { Count } #[contractimpl] impl Test {pub fn f(e:Env,v:Map<u32,Key>)->Map<u32,Key>{e.storage().instance().set(&Key::Count,&true);v}}");
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(interface(&wasm, "Example")
        .unwrap()
        .source
        .contains("enum Key"));
}

#[test]
fn instance_and_code_extend_together() {
    let proof=model("#[contractimpl] impl Test {pub fn extend(e:Env) uses { e.storage().instance().extend_ttl(15000, 25000) } { e.storage().instance().extend_ttl(15000, 25000); }}");
    assert!(proof.contains("extend"));
}

#[test]
fn a_map_can_supply_an_empty_default_for_missing_storage() {
    let source=contract("#[contractimpl] impl Test {pub fn lookup(e:Env)->Map<u32,u32>{e.storage().instance().get(&1).unwrap_or(Map::new(&e))}}");
    compile_unverified(&source).unwrap();
}

#[test]
fn bytes_can_supply_an_empty_default_for_missing_storage() {
    let source=contract("#[contractimpl] impl Test {pub fn lookup(e:Env)->Bytes{e.storage().instance().get(&1).unwrap_or(Bytes::new(&e))}}");
    compile_unverified(&source).unwrap();
}

#[test]
fn the_instance_ttl_limit_requires_all_three_durations() {
    let msg = error("#[contractimpl] impl Test {pub fn extend(e:Env) {e.storage().instance().extend_ttl_with_limits(100, 10);}}");
    assert!(msg.contains("expects 3 arguments"), "{msg}");
}

#[test]
fn a_tuple_field_keeps_a_storage_key_in_the_interface() {
    let source = contract(
        r#"
        #[contracttype] enum Key { Count }
        #[contracttype] struct Entry(Key, u32);
        #[contractimpl] impl Test {
            pub fn exists(e:Env)->bool { e.storage().instance().has(&Key::Count) }
            pub fn echo(x:Entry)->Entry { x }
        }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(interface(&wasm, "Reader")
        .unwrap()
        .source
        .contains("enum Key"));
}

#[test]
fn a_result_keeps_its_success_type_in_the_interface() {
    let source = contract(
        r#"
        #[contracttype] enum Key { Count }
        #[contracterror] enum Missing { Empty=1 }
        #[contractimpl] impl Test {
            pub fn exists(e:Env)->bool { e.storage().instance().has(&Key::Count) }
            pub fn entry()->Result<Key,Missing> { Ok(Key::Count) }
        }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    assert!(interface(&wasm, "Reader")
        .unwrap()
        .source
        .contains("enum Key"));
}

#[test]
fn an_undeclared_write_suggests_the_constant_for_the_matching_storage_domain() {
    let msg = rejected(
        r#"
        const A:u32=1;
        const B:Symbol=symbol_short!("other");
        const FLAG:Symbol=symbol_short!("enabled");
        #[contractimpl] impl Test {
            pub fn f(e:Env) reads {} {e.storage().persistent().set(&FLAG,&true);}
        }"#,
    );
    assert!(msg.contains("Missing modifies rule"), "{msg}");
    assert!(msg.contains("modifies { persistent[FLAG] }"), "{msg}");
}

#[test]
fn a_shadowed_constant_is_not_suggested_as_a_frame() {
    let msg = rejected(
        r#"
        const ID:Symbol=symbol_short!("id");
        #[contractimpl] impl Test {
            pub fn save(e:Env,ID:u32) reads {} {e.storage().temporary().set(&symbol_short!("id"),&ID);}
        }"#,
    );
    assert!(
        msg.contains(r#"modifies { temporary[symbol_short!("id")] }"#),
        "{msg}"
    );
}

#[test]
fn a_long_symbol_never_gets_an_invalid_short_literal_suggestion() {
    let msg = rejected(
        r#"
        #[contractimpl] impl Test {
            pub fn save(e:Env) reads {} {e.storage().instance().set(&Symbol::new(&e,"LongSymbol"),&2u32);}
        }"#,
    );
    assert!(
        msg.contains(r#"modifies { instance[symbol!("LongSymbol")] }"#),
        "{msg}"
    );
}

#[test]
fn an_indexed_write_never_suggests_a_key_local_to_the_body() {
    let msg = rejected(
        r#"
        #[contracttype] enum Key { Balance(Address) }
        #[contractimpl] impl Test {
            pub fn save(e:Env, owner:Address) reads {} {
                let key = Key::Balance(owner);
                e.storage().persistent().set(&key, &1u32);
            }
        }"#,
    );
    assert!(msg.contains("Missing modifies rule"), "{msg}");
    assert!(msg.contains("Unexpected write"), "{msg}");
    assert!(!msg.contains("Declare modifies"), "{msg}");
}

#[test]
fn a_parenthesized_unrelated_symbol_cannot_name_the_written_key() {
    let msg = rejected(
        r#"
        const BACKUP:Symbol = (symbol_short!("backup"));
        #[contractimpl] impl Test {
            pub fn save(e:Env) reads {} {
                e.storage().instance().set(&symbol_short!("primary"), &1u32);
            }
        }"#,
    );
    assert!(
        msg.contains(r#"modifies { instance[symbol_short!("primary")] }"#),
        "{msg}"
    );
    assert!(!msg.contains("BACKUP"), "{msg}");
}

#[test]
fn a_tagged_singleton_is_never_suggested_as_a_bare_symbol() {
    let msg = rejected(
        r#"
        #[contracttype] enum Key {Votes}
        #[contractimpl] impl Test {
            pub fn save(e:Env) reads {} {e.storage().instance().set(&Key::Votes,&2u32);}
        }"#,
    );
    assert!(msg.contains("Unexpected write"), "{msg}");
    assert!(!msg.contains("Declare modifies"), "{msg}");
}

#[test]
fn bytes_and_fixed_bytes_can_read_the_same_ledger_key() {
    let proof = model(
        r#"
        #[contractimpl] impl Test {
            pub fn save(e:Env,key:BytesN<32>, n:u32)->u32
                reads { persistent[key] }
                modifies { persistent[key] }
                ensures { result==n }
            {
                let storage=e.storage().persistent();
                storage.set(&key,&n);
                storage.get(&key.to_bytes()).unwrap()
            }
        }"#,
    );
    assert!(proof.contains("save"));
}

#[test]
fn variable_and_fixed_bytes_cannot_store_incompatible_types() {
    let msg = error(
        r#"
        #[contractimpl] impl Test {
            pub fn save(e:Env,key:BytesN<32>) {
                let storage=e.storage().persistent();
                storage.set(&key,&true);
                storage.set(&key.to_bytes(),&7u32);
            }
        }"#,
    );
    assert!(msg.contains("expected Bool"), "{msg}");
}

#[test]
fn an_executable_reference_cannot_be_deleted() {
    let msg=error("#[contractimpl] impl Test {pub fn f(e:Env,tag:String){ e.executable_refs().remove(&tag); }}");
    assert!(
        msg.contains("unsupported executable reference operation remove"),
        "{msg}"
    );
}

#[test]
fn a_short_hash_is_not_a_valid_executable_reference() {
    let msg=error("#[contractimpl] impl Test {pub fn f(e:Env,tag:String,h:BytesN<16>){ e.executable_refs().set(&tag,&h); }}");
    assert!(msg.contains("expected BytesN(32)"), "{msg}");
}

#[test]
fn an_old_release_table_cannot_hide_a_reference_alias() {
    let msg=error("#[executable_ref] static Versions:Table<String,BytesN<32>>; #[contractimpl] impl Test {pub fn f(e:Env,tag:String)->bool{ e.executable_refs().has(&tag) }}");
    assert!(
        msg.contains("either SDK storage or static storage"),
        "{msg}"
    );
}

#[test]
fn release_hashes_are_inferred_without_a_setter() {
    let proof = model(
        r#"
        #[contractimpl] impl Test {
            pub fn lookup(e:Env,tag:String)->BytesN<32>
                reads { executable_refs[tag] }
                ensures { executable_refs[tag]==Some(result) }
            { e.executable_refs().get(&tag).unwrap() }
        }"#,
    );
    assert!(proof.contains("lookup"));
}

#[test]
fn an_unconstrained_storage_integer_has_the_rust_signed_default() {
    let plain = contract(
        r#"#[contractimpl] impl Test {
        pub fn post(e: Env) { e.storage().instance().set(&symbol_short!("A"), &42); }
    }"#,
    );
    let signed = plain.replace("&42", "&42i32");
    let unsigned = plain.replace("&42", "&42u32");
    let compiled = compile_unverified(&plain).unwrap().wasm;
    assert_eq!(compiled, compile_unverified(&signed).unwrap().wasm);
    assert_ne!(compiled, compile_unverified(&unsigned).unwrap().wasm);
}

#[test]
fn a_later_known_storage_read_cannot_silently_retype_an_independent_write() {
    let text = r#"#[contractimpl] impl Test {
        pub fn read(e:Env) -> Option<u32> {e.storage().persistent().get(&symbol_short!("slot"))}
        pub fn store(e:Env) {e.storage().persistent().set(&symbol_short!("slot"), &5);}
    }"#;
    assert!(error(text).contains("expected U32, got I32"));
}

#[test]
fn a_turbofish_can_select_an_unsigned_storage_value() {
    let direct = contract(
        r#"#[contractimpl] impl Test {
        pub fn save(e: Env) { e.storage().temporary().set::<_, u32>(&symbol_short!("K"), &1); }
    }"#,
    );
    let suffixed = direct
        .replace("set::<_, u32>", "set")
        .replace("&1", "&1u32");
    assert_eq!(
        compile_unverified(&direct).unwrap().wasm,
        compile_unverified(&suffixed).unwrap().wasm
    );
}

#[test]
fn a_typed_fallback_selects_the_schema_for_an_unannotated_local() {
    model(
        r#"const KEY:Symbol=symbol_short!("KEY");
        #[contractimpl] impl Test {
            pub fn known(e: Env) -> bool reads {instance[KEY]}
                ensures {result == (old(instance[KEY]).unwrap_or(-1i64) >= 0)}
            {let n=e.storage().instance().get(&KEY).unwrap_or(-1i64); n>=0}
        }"#,
    );
}

#[test]
fn a_prior_write_does_not_select_a_different_type_for_an_unsuffixed_fallback() {
    let message = error(
        r#"#[contractimpl] impl Test {
        pub fn save(e:Env){e.storage().instance().set(&symbol_short!("A"),&7u32);}
        pub fn positive(e:Env) -> bool {
            let n = e.storage().instance().get(&symbol_short!("A")).unwrap_or(0);
            n > 0
        }
    }"#,
    );
    assert!(message.contains("stores U32, got I32"), "{message}");
}

#[test]
fn an_explicit_binding_prevents_an_ambiguous_read_after_an_unsigned_write() {
    model(
        r#"const A:Symbol=symbol_short!("A"); #[contractimpl] impl Test {
        pub fn save(e:Env) modifies {instance[A]} {e.storage().instance().set(&A,&7u32);}
        pub fn positive(e:Env) -> bool reads {instance[A]} ensures {result == (old(instance[A]).unwrap_or(0)>0)} {
            let n: u32 = e.storage().instance().get(&A).unwrap_or(0);
            n > 0
        }
    }"#,
    );
}

#[test]
fn an_unsuffixed_storage_fallback_can_take_its_type_from_the_right_operand() {
    model(
        r#"const K:Symbol=symbol_short!("K");
        #[contractimpl] impl Test {
            pub fn sufficient(e:Env, amount:i128)->bool
                reads {persistent[K]}
                ensures {result == (old(persistent[K]).unwrap_or(0) - amount >= 0)}
            {let x = e.storage().persistent().get(&K).unwrap_or(0) - amount; x >= 0}
        }"#,
    );
}

#[test]
fn a_ledger_timestamp_determines_an_unannotated_fallback_type() {
    model(
        r#"const K:Symbol=symbol_short!("K");
        #[contractimpl] impl Test {
            pub fn active(e:Env)->bool
                reads {persistent[K]}
                ensures {result == (old(persistent[K]).unwrap_or(0) > e.ledger().timestamp())}
            {e.storage().persistent().get(&K).unwrap_or(0) > e.ledger().timestamp()}
        }"#,
    );
}
