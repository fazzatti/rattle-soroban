use crate::{contract, error, model, rejected};
use rattle_soroban::{compile_unverified, interface};

#[path = "storage/borrowed.rs"]
mod borrowed;
#[path = "storage/byte_arrays.rs"]
mod byte_arrays;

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
fn incompatible_typed_read_through_an_equivalent_enum_key_traps() {
    let source = r#"#[contracttype] enum A{Votes(Address)} #[contracttype] enum B{Votes(Address)}
        #[contractimpl] impl Test{
          pub fn set(e:Env,a:Address,bad:bool) -> u32
            reads {persistent[B::Votes(a)]} modifies {persistent[A::Votes(a)]}
            requires {!bad} traps_if {bad} ensures {result == 7}
          {
            let s=e.storage().persistent();
            if bad {s.set(&A::Votes(a),&true);} else {s.set(&A::Votes(a),&7u32);}
            let got:Option<u32>=s.get(&B::Votes(a));
            got.unwrap()
          }
        }"#;
    model(source);
    assert!(
        rejected(&source.replace("requires {!bad}", "requires {true}"))
            .contains("Verification failed")
    );
}

#[test]
fn different_payload_types_on_one_tag_use_the_serialized_key() {
    let src = r#"#[contracttype] enum A { P(u32) } #[contracttype] enum B { P(i32) }
        #[contractimpl] impl Test{
           pub fn put(env:Env) -> u32
            reads {persistent[B::P(0)]} modifies {persistent[A::P(0)],persistent[B::P(0)]}
            requires {true} ensures {result == 8}
           {
              let db=env.storage().persistent();
              db.set(&A::P(0),&7u32);
              db.set(&B::P(0),&8u32);
              db.get::<_,u32>(&B::P(0)).unwrap()
           }
        }"#;
    model(src);
    assert!(rejected(&src.replace("result == 8", "result == 7")).contains("ensures"));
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
fn a_dynamic_symbol_can_replace_a_differently_typed_literal() {
    let s = r#"const X:Symbol=symbol_short!("X");
       #[contractimpl] impl Test {
        pub fn put(e:Env) modifies {temporary[X]} {e.storage().temporary().set(&X,&true);}
        pub fn write(e:Env,k:Symbol) -> u64
            reads {temporary[k]} modifies {temporary[k]} requires {true} ensures {result==1}
        {
            let db=e.storage().temporary();
            db.set(&k,&1u64);
            db.get::<_,u64>(&k).unwrap()
        }
    }"#;
    model(s);
    let wrong = s.replace("db.set(&k,&1u64)", "db.set(&k,&true)");
    assert!(rejected(&wrong).contains("No successful execution"));
}

#[test]
fn a_raw_val_key_cannot_hide_an_alias_with_a_typed_key() {
    let s = r#"#[contractimpl] impl Test {
        pub fn put(e:Env,k:Val)
            modifies { instance[k], instance[1u32] }
            ensures { instance[k] == Some(false) }
        {
            e.storage().instance().set(&k,&false);
            e.storage().instance().set(&1u32,&true);
        }
    }"#;
    assert!(rejected(s).contains("Verification failed"));
    model(&s.replace("instance[k] == Some(false)", "instance[1u32] == Some(true)"));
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
fn variable_and_fixed_bytes_share_the_same_wire_key_when_values_change_type() {
    let src = r#"#[contractimpl] impl Test {
        pub fn save(e:Env,key:BytesN<32>) -> u32
            reads {persistent[key]} modifies {persistent[key]} requires {true} ensures {result==7}
        {
            let storage=e.storage().persistent();
            storage.set(&key,&true);
            storage.set(&key.to_bytes(),&7u32);
            storage.get::<_,u32>(&key).unwrap()
        }
    }"#;
    model(src);
    let stale = src.replace("storage.set(&key.to_bytes(),&7u32);", "");
    assert!(rejected(&stale).contains("No successful execution"));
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
    let wasm = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    assert_eq!(wasm(text), wasm(&text.replace("&5", "&5i32")));
    assert_ne!(wasm(text), wasm(&text.replace("&5", "&5u32")));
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
    let src = r#"const A:Symbol=symbol_short!("A"); #[contractimpl] impl Test {
        pub fn positive(e:Env,write:bool) -> bool
            reads {instance[A]} modifies {instance[A]}
            requires {!write} traps_if {write} ensures {!result}
        {
            let s=e.storage().instance();
            s.remove(&A);
            if write { s.set(&A,&7u32); }
            let n = s.get(&A).unwrap_or(0);
            n > 0
        }
    }"#;
    model(src);
    let wasm = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    assert_eq!(wasm(src), wasm(&src.replace("or(0)", "or(0i32)")));
    assert_ne!(wasm(src), wasm(&src.replace("or(0)", "or(0u32)")));
    assert!(rejected(&src.replace("or(0)", "or(0u32)")).contains("traps_if"));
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

#[test]
fn explicit_key_parameters_preserve_the_key_width_and_stored_value() {
    let src = r#"#[contractimpl] impl Test {pub fn save(e:Env,n:i128)->i128
        modifies { persistent[1u32] }
        ensures { result == n }
        {
            let cache=e.storage().persistent();
            cache.set::<u32,_>(&1,&n);
            cache.get::<u32,i128>(&1).unwrap()
        }}"#;
    model(src);
    assert!(error(&src.replace("::<u32,_>(&1", "::<u32,_>(&1i32")).contains("U32"));
    let other = r#"#[contractimpl]impl Test{pub fn remove(e:Env,x:u32) {
        let s=e.storage().temporary();
        if s.has::<u32>(&x){s.remove::<u32>(&x);}
    }}"#;
    compile_unverified(&contract(other)).unwrap();
    assert!(error(
        "#[contractimpl] impl Test{pub fn probe(e:Env)->bool{e.executable_refs().has::<u32>(&0)}}"
    )
    .contains("String"));
}

#[test]
fn token_metadata_and_standard_events_have_the_sdk_shapes() {
    let src = r#"
        use soroban_token_sdk::{metadata::{Metadata, TokenMetadata},TokenUtils,events};
        #[contractimpl]impl Test{
            pub fn initialize(e:Env,name:String, symbol:String)->u32
             modifies {instance[symbol_short!("METADATA")]}
             ensures {result==7}
            {
                let data=TokenMetadata{decimal:7,name,symbol};
                Metadata::new(&e).set_metadata(&data);
                TokenUtils::new(&e).metadata().get_metadata().decimal
            }
        }"#;
    model(src);
    assert!(error(&src.replace(".get_metadata()", ".get_metadata(&e)")).contains("token metadata"));
    assert!(error("use soroban_token_sdk::events::Unknown;").contains("supported SDK"));
    for (kind, fields) in [
        ("Approve", "from,spender:to,amount,live_until_ledger:200"),
        ("Transfer", "from,to,amount,to_muxed_id:None"),
        ("TransferWithAmountOnly", "from,to,amount"),
        ("Mint", "to,to_muxed_id:Some(5),amount"),
        ("MintWithAmountOnly", "to,amount"),
        ("Burn", "from,amount"),
        ("Clawback", "from,amount"),
    ] {
        let body=format!("use soroban_token_sdk::events; #[contractimpl] impl Test{{pub fn run(e:Env,from:Address,to:Address,amount:i128){{events::{kind}{{{fields}}}.publish(&e);}}}}");
        compile_unverified(&contract(&body)).unwrap_or_else(|e| panic!("{kind}: {e}"));
    }
}

#[test]
fn broadening_a_domain_replays_earlier_keys_and_allows_aliases() {
    for typed in ["42u32", "symbol_short!(\"T\")", "Key::Seat(n)", "(n, 7u32)"] {
        let source = format!(
            r#"#[contracttype] enum Key {{ Seat(u32) }}
            #[contractimpl] impl Test {{
                pub fn store(e:Env, n:u32, raw:Val)
                    modifies {{ persistent[{typed}], persistent[raw] }}
                    ensures {{ persistent[raw] == Some(9u32) }}
                {{
                    let s=e.storage().persistent();
                    s.set(&{typed}, &3u32);
                    s.set(&raw, &9u32);
                }}
            }}"#
        );
        model(&source);
        let alias = source.replace(
            "persistent[raw] == Some(9u32)",
            &format!("persistent[{typed}] == Some(3u32)"),
        );
        assert!(rejected(&alias).contains("Verification failed"), "{typed}");
        let frame = source.replace(", persistent[raw]", "");
        assert!(rejected(&frame).contains("Verification failed"), "{typed}");
    }
}

#[test]
fn a_tagged_key_and_the_equivalent_tuple_share_the_wire_entry() {
    let source = r#"#[contracttype] enum Key { Seat(u32), Open }
        #[contractimpl] impl Test {
            pub fn store(e:Env,n:u32) -> u32
                reads{persistent[(symbol_short!("Seat"),n)]}
                modifies{persistent[(symbol_short!("Seat"),n)],persistent[Key::Open]}
                ensures{persistent[Key::Seat(n)] == Some(n)}
                ensures{persistent[(symbol_short!("Open"),)].is_none()}
                ensures{result == n}
            {
                let s=e.storage().persistent();
                let key=Key::Seat(n);
                s.remove(&(symbol_short!("Open"),));
                s.set(&key,&n);
                s.get(&(symbol_short!("Seat"),n)).unwrap()
            }
        }"#;
    model(source);
    let wrong = source.replace("s.set(&key", "s.set(&(symbol_short!(\"seat\"),n)");
    assert!(rejected(&wrong).contains("Verification failed"));
}

#[test]
fn identical_records_and_collections_are_valid_storage_keys() {
    for (key, ty) in [
        ("row", "Row"),
        ("row", "(Symbol,u32)"),
        ("row", "Map<Symbol,u32>"),
        ("row", "Vec<u32>"),
        ("row", "Pair"),
        ("row", "Ticket"),
        ("row", "Flag"),
        ("row", "Option<u32>"),
    ] {
        let src = format!(
            r#"#[contracttype] struct Row {{ value:u32 }}
            #[contracttype] struct Pair(Symbol,u32);
            #[contracttype] enum Ticket{{ Line(u32), Empty }}
            #[contracttype] #[repr(u32)] enum Flag{{ One=1, Two=2 }}
            #[contractimpl] impl Test {{
                pub fn store(e:Env,row:{ty},n:u32)->u32
                    reads{{temporary[{key}]}}
                    modifies{{temporary[{key}]}}
                    ensures{{result==n && temporary[{key}]==Some(n)}}
                {{
                    let s=e.storage().temporary();
                    s.set(&{key},&n);
                    s.get(&{key}).unwrap()
                }}
            }}"#
        );
        model(&src);
        assert!(rejected(&src.replace("result==n", "result!=n")).contains("Verification failed"));
    }
}

#[test]
fn only_the_complete_byte_view_can_name_the_entire_stored_key() {
    let source = r#"#[contractimpl] impl Test {
        pub fn run(e: Env, key: BytesN<4>, value: u32)->u32
           reads { temporary[key] }
           modifies { temporary[key] }
           ensures { result == value }
        {
            let data=key.to_array();
            let s=e.storage().temporary();
            s.set(&data,&value);
            s.get(&&data[..]).unwrap()
        }
    }"#;
    model(source);
    for part in ["[..3]", "[1..]", "[1..3]", "[0..0]"] {
        let wrong = source.replace("[..]", part);
        assert!(rejected(&wrong).contains("Verification failed"), "{part}");
    }
}

#[test]
fn a_dynamic_vector_key_can_hit_a_tagged_entry_but_a_map_cannot() {
    let source = r#"#[contracttype] enum Key { Paid(u32) }
        #[contractimpl] impl Test {
            pub fn run(e: Env, row:Vec<Val>, m:Map<Symbol,Val>, n:u32)
                modifies { temporary[Key::Paid(n)], temporary[row], temporary[m] }
                ensures { temporary[row]==Some(n) }
                ensures { temporary[m]==Some(false) }
            {
                let cache=e.storage().temporary();
                cache.set(&Key::Paid(n), &1u32);
                cache.set(&row,&n);
                cache.set(&m,&false);
            }
        }"#;
    model(source);
    let collision = source.replace(
        "temporary[row]==Some(n)",
        "temporary[Key::Paid(n)]==Some(1u32)",
    );
    assert!(rejected(&collision).contains("Verification failed"));
    for typed in ["12u32", "symbol_short!(\"Paid\")"] {
        let s = format!(
            r#"#[contractimpl] impl Test {{
          pub fn f(e:Env,key:Val) -> u32
             reads {{persistent[{typed}]}} modifies {{persistent[key],persistent[{typed}]}}
             requires {{true}} ensures {{result==1}}
          {{
            let s=e.storage().persistent();
            s.set(&key,&true);
            s.set(&{typed},&1u32);
            s.get::<_,u32>(&{typed}).unwrap()
          }}
        }}"#
        );
        model(&s);
        let conflict = s
            .replace("s.set(&key,&true);", "")
            .replace("s.get::<_", "s.set(&key,&true); s.get::<_");
        assert!(rejected(&conflict).contains("Verification failed"));
    }
}

#[test]
fn specializing_a_generic_cannot_keep_stale_literal_storage_slots() {
    let source = r#"fn ident<T:Copy>(v:T)->T {v}
        #[contractimpl] impl Test {
            pub fn put(e:Env, raw:Val)
                modifies { instance[symbol_short!("A")], instance[raw] }
                ensures { A == old(A) }
            {
                let s=e.storage().instance();
                s.set(&symbol_short!("A"), &ident(1u32));
                s.set(&raw,&2u32);
            }
        }"#;
    // The shorthand must disappear as soon as the domain accepts arbitrary
    // keys. A second pass used to leave A behind as an unwritten slot.
    for call in ["ident(1u32)", "1u32"] {
        let case = source.replace("ident(1u32)", call);
        let why = error(&case);
        assert!(why.contains("unknown value A"), "{why}");
        let check = |claim: &str| case.replace("A == old(A)", claim);
        model(&check("instance[raw] == Some(2u32)"));
        let wrong = check(r#"instance[symbol_short!("A")] == Some(1u32)"#);
        assert!(rejected(&wrong).contains("Verification failed"));
    }
}

#[test]
fn sdk_string_literals_and_rust_text_share_a_key_but_bytes_do_not() {
    let source = r#"#[contractimpl] impl Test {
        pub fn store(e:Env, n:u32)->u32
            reads { instance["Code"] }
            modifies { instance["Code"], instance[b"Code"] }
            ensures { result == n }
        {
            let s=e.storage().instance();
            s.set(&"Code",&n);
            s.set(&b"Code",&7u32);
            s.get(&String::from_str(&e,"Code")).unwrap()
        }
    }"#;
    model(source);
    let wrong = source.replace(r#"&e,"Code""#, r#"&e,"code""#);
    assert!(rejected(&wrong).contains("Verification failed"));

    let dynamic = r#"#[contractimpl] impl Test {
        pub fn round_trip(s:String, b:Bytes)
            reads {}
            ensures { s.to_bytes().to_string() == s }
            ensures { b.to_string().to_bytes() == b }
        {}
    }"#;
    model(dynamic);
    assert!(rejected(&dynamic.replace("== b", "!= b")).contains("Verification failed"));
}

#[test]
fn wire_presence_survives_unwrap_or_after_a_conditional_write() {
    let source = r#"const FLAG: Symbol=symbol_short!("FLAG");
    #[contractimpl] impl Test {
        pub fn keep(e:Env, seed:u32)->(bool,bool)
            reads{temporary[FLAG]} modifies{temporary[FLAG]}
            ensures { result.0 == (seed!=1) }
            ensures { result.1 == (seed>=2) }
        {
            let s=e.storage().temporary();
            if seed==0 {
                s.remove(&FLAG);
            } else if seed==1 {
                s.set(&FLAG,&Some(Val::from_void().to_val()));
            } else {
                s.set(&FLAG,&Some(Val::from_u32(seed).to_val()));
            }
            let saved=s.update::<_,Option<Val>>(&FLAG, |old| {
                old.unwrap_or(Some(Val::from_void().to_val()))
            });
            let now:Option<Option<Val>>=s.get(&FLAG);
            (saved.is_some(),now.unwrap().is_some())
        }
    }"#;
    model(source);
    for wrong in ["seed==0", "seed>2", "seed>=1"] {
        assert!(rejected(&source.replace("seed>=2", wrong)).contains("Verification failed"));
    }
}

#[test]
fn a_host_read_can_reissue_an_object_handle_for_the_same_val() {
    let source = r#"#[contractimpl] impl Test {
        pub fn read(e:Env,x:Val)->(bool,bool)
            reads{instance[1u32]} modifies{instance[1u32]}
            ensures{result.0}
        {
            let s=e.storage().instance();
            s.set(&1u32,&x);
            let y:Val=s.get(&1u32).unwrap();
            (x.is_object()==y.is_object(),x.shallow_eq(&y))
        }
    }"#;
    model(source);
    assert!(rejected(&source.replace("result.0", "result.1")).contains("Verification failed"));
}

#[test]
fn executable_reference_reads_must_request_a_full_hash() {
    let source = r#"#[contractimpl] impl Test {
        pub fn version(e:Env,tag:String)->Option<BytesN<16>> {
            e.executable_refs().get(&tag)
        }
    }"#;
    let why = error(source);
    assert!(why.contains("stores BytesN(32), got BytesN(16)"), "{why}");
    compile_unverified(&contract(&source.replace("<16>", "<32>"))).unwrap();
}
