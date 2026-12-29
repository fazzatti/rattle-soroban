mod arguments;
mod bindings;
mod constructors;
mod deployment;
mod digests;
mod draws;
mod logs;
mod owned;
mod qualified;
mod values;
use crate::{contract, error, model};
use rattle_soroban::compile_unverified;

#[test]
fn an_assertion_message_keeps_rust_trap_semantics() {
    model(
        r#"#[contractimpl] impl Test {pub fn f(a:bool) requires { a } traps_if { !a }{assert!(a,"not ready");}}"#,
    );
}

#[test]
fn value_environment_requires_an_sdk_object() {
    let err =
        error("#[contractimpl] impl Test {pub fn f(x:u32)->u32{x.env().ledger().sequence()}}");
    assert!(err.contains("unknown method env"), "{err}");
}

#[test]
fn logs_require_a_literal_message() {
    let err =
        error("#[contractimpl] impl Test {pub fn f(e:Env,msg:String){e.logs().add(msg,&[]);}}");
    assert!(err.contains("literal message"), "{err}");
}

#[test]
fn logs_require_an_array_of_arguments() {
    let err = error(
        r#"#[contractimpl] impl Test {pub fn f(e:Env,args:Vec<Val>){e.logs().add("label",&args);}}"#,
    );
    assert!(err.contains("array literal"), "{err}");
}

#[test]
fn publishing_an_arbitrary_value_as_an_event_is_rejected() {
    let err =
        error("#[contractimpl] impl Test {pub fn f(e:Env,x:Val){e.events().publish_event(x);}}");
    assert!(err.contains("event struct literal"), "{err}");
}

#[test]
fn ordinary_bytes_are_not_a_trusted_digest() {
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env,h:BytesN<32>,sig:BytesN<64>){e.crypto().secp256k1_recover(&h,&sig,0);}}");
    assert!(err.contains("expects a digest"), "{err}");
}

#[test]
fn a_reassigned_digest_loses_its_provenance() {
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env,b:Bytes,h:BytesN<32>,sig:BytesN<64>){let mut d=e.crypto().sha256(&b);d=h;e.crypto().secp256k1_recover(&d,&sig,0);}}");
    assert!(err.contains("expects a digest"), "{err}");
}

#[test]
fn a_curve_point_requires_a_typed_wrapper() {
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env,b:BytesN<64>)->bool{e.crypto().bn254().g1_is_on_curve(b)}}");
    assert!(
        err.contains("expected Curve(Bn254G1Affine), got BytesN(64)"),
        "{err}"
    );
}

#[test]
fn a_curve_service_cannot_receive_another_curves_wrapper() {
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env,b:BytesN<96>)->bool{e.crypto().bn254().g1_is_on_curve(&Bls12381G1Affine::from_bytes(b))}}");
    assert!(
        err.contains("expected Curve(Bn254G1Affine), got Curve(Bls12381G1Affine)"),
        "{err}"
    );
}

#[test]
fn unknown_crypto_calls_are_rejected_before_codegen() {
    let err = error("#[contractimpl] impl Test {pub fn f(e:Env){e.crypto().unsupported();}}");
    assert!(err.contains("unsupported crypto method"), "{err}");
}

#[test]
fn sdk_byte_array_draws_accept_inferred_and_qualified_types() {
    model(
        r#"use soroban_sdk::prng::{Fill, Gen};
        #[contractimpl] impl Test {
            pub fn batches(e: Env) -> (BytesN<4>, BytesN<6>, BytesN<8>)
                reads { }
                ensures { result.0.len() == 4 && result.1.len() == 6 && result.2.len() == 8 }
            {
                let rng = e.prng();
                let x = <[u8; 4]>::gen(&rng);
                let y = <[u8; 6] as Gen>::gen(&rng);
                let mut z = rng.gen::<[u8; 8]>();
                <[u8; 8] as Fill>::fill(&mut z, &rng);
                (BytesN::from_array(&e, &x), BytesN::from_array(&e, &y), BytesN::from_array(&e, &z))
            }
            pub fn inferred(e: Env) -> BytesN<4> reads { } ensures { result.len() == 4 } {
                let mut bytes: [u8; 4] = e.prng().gen();
                bytes.fill(&e.prng());
                e.prng().fill::<[u8]>(&mut bytes);
                BytesN::from_array(&e, &bytes)
            }
        }"#,
    );
}

#[test]
fn the_source_model_reconstructs_dynamic_prng_lengths_without_fixing_the_draw() {
    let body = r#"#[contractimpl] impl Test {
        pub fn range(e: Env, start: u32, end: u32) -> BytesN<8>
            reads { }
            requires { start <= end && end <= 8 }
            traps_if { start > end || end > 8 }
            ensures { result.len() == 8 }
        {
            let mut a = [165u8; 8];
            e.prng().fill(&mut a[start as usize..end as usize]);
            BytesN::from_array(&e, &a)
        }
    }"#;
    let projection = model(body);
    assert!(projection.contains("claim_range_0("), "{projection}");
    assert!(projection.contains(" - "), "{projection}");
    for wrong in ["result.len() == 9", "result.get_unchecked(3) == 165"] {
        let err = crate::rejected(&body.replace("result.len() == 8", wrong));
        assert!(err.contains("ensures"), "{err}");
    }
}

#[test]
fn conditional_append_must_really_skip_an_empty_slice() {
    let body = r#"#[contractimpl] impl Test {
        pub fn append(e: Env, n: u32) -> Bytes
            reads { }
            requires { n <= 3 }
            ensures { result.len() == 1 + n }
        {
            let a = Bytes::from_array(&e, &[1u8]);
            let b = Bytes::from_array(&e, &[2u8, 3, 4]);
            if n == 0 { a } else {
                let mut c = a;
                c.append(&b.slice(0..n));
                c
            }
        }
        pub fn ordinary(e: Env, skip: bool) -> Bytes reads { } ensures { result.len() == 1 } {
            let mut bytes = [0u8; 1];
            bytes.fill(4);
            let a = Bytes::from_array(&e, &bytes);
            if skip { a } else { a.slice(0..1) }
        }
        pub fn either(e: Env, b: BytesN<2>, first: bool) -> Bytes reads { } ensures { result.len() == 2 } {
            if first { Bytes::from_array(&e, &[4u8, 5]) } else { b.into_bytes() }
        }
    }"#;
    let projection = model(body);
    assert!(projection.contains("claim_append_0"), "{projection}");
    for wrong in [
        body.replace("b: BytesN<2>", "b: BytesN<3>"),
        body.replace("if n == 0", "if n == 1"),
    ] {
        let err = crate::rejected(&wrong);
        assert!(err.contains("ensures"), "{err}");
    }
}

#[test]
fn a_prng_draw_updates_only_the_borrowed_window() {
    let source = r#"use soroban_sdk::prng::Fill;
        #[contractimpl] impl Test {
            pub fn draw(e: Env) -> BytesN<6>
                reads { }
                ensures { result.get_unchecked(0) == 9 && result.get_unchecked(5) == 9 }
            {
                let mut bytes = [9u8; 6];
                let window = &mut bytes[1..5];
                Fill::fill(window, &e.prng());
                <[u8] as Fill>::fill(&mut bytes[2..4], &e.prng());
                e.prng().fill::<[u8]>(&mut bytes[4..5]);
                BytesN::from_array(&e, &bytes)
            }
        }"#;
    model(source);
    let false_claim = source.replace("get_unchecked(5) == 9", "get_unchecked(5) == 10");
    let err = crate::rejected(&false_claim);
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn byte_fill_rejects_non_mutable_or_wrongly_typed_buffers_and_spec_mutation() {
    for (body, expected) in [
        ("let a = [0u8; 3]; e.prng().fill(&a[..]);", "&mut local"),
        (
            "let mut a = [0u8; 3]; e.prng().fill::<[u8; 2]>(&mut a);",
            "does not match",
        ),
        (
            "let mut a = [0u32; 3]; e.prng().fill(&mut a[..]);",
            "use u64 or BytesN",
        ),
        (
            "let mut a = [0u8; 3]; e.prng().fill::<[u32]>(&mut a[..]);",
            "does not match",
        ),
        ("let _a = e.prng().gen::<[u32; 3]>();", "use u64 or BytesN"),
        ("e.prng().shuffle(v);", "expects &mut local"),
        (
            "let mut data = v; e.prng().shuffle::<Vec<u64>>(&mut data);",
            "does not match",
        ),
    ] {
        let err = error(&format!(
            "#[contractimpl] impl Test {{ pub fn f(e: Env, v: Vec<u32>) {{ {body} }} }}"
        ));
        assert!(err.contains(expected), "{body}: {err}");
    }
    let err = error(
        "#[contractimpl] impl Test { pub fn f(e: Env, b: Bytes) ensures { e.prng().fill(&mut b) == () } {} }",
    );
    assert!(err.contains("fill belongs in the function body"), "{err}");
}

#[test]
fn gen_is_not_a_general_number_generator() {
    let err = error("#[contractimpl] impl Test {pub fn f(e:Env)->u32{e.prng().gen::<u32>()}}");
    assert!(err.contains("use u64 or BytesN"), "{err}");
}

#[test]
fn the_prng_output_argument_must_be_a_type() {
    let err = error("#[contractimpl] impl Test {pub fn f(e:Env)->u64{e.prng().gen::<32>()}}");
    assert!(err.contains("output type"), "{err}");
}

#[test]
fn a_single_limit_does_not_mean_an_inclusive_random_range() {
    let err = error("#[contractimpl] impl Test {pub fn f(e:Env)->u64{e.prng().gen_range(100)}}");
    assert!(err.contains("u64 range"), "{err}");
}

#[test]
fn fill_requires_a_mutable_reference() {
    let err =
        error("#[contractimpl] impl Test {pub fn f(e:Env){let mut n=0u64; e.prng().fill(n);}}");
    assert!(err.contains("&mut local"), "{err}");
}

#[test]
fn shuffle_requires_a_mutable_vector() {
    let err =
        error("#[contractimpl] impl Test {pub fn f(e:Env,v:Vec<u32>){e.prng().shuffle(&mut v);}}");
    assert!(err.contains("use let mut"), "{err}");
}

#[test]
fn explicit_fill_types_must_match_the_destination() {
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env){let mut n=0u64; e.prng().fill::<BytesN<3>>(&mut n);}}");
    assert!(err.contains("does not match"), "{err}");
}

#[test]
fn gen_len_rejects_a_fixed_length_type_argument() {
    let err =
        error("#[contractimpl] impl Test {pub fn f(e:Env){e.prng().gen_len::<BytesN<2>>(2);}}");
    assert!(err.contains("unsupported PRNG"), "{err}");
}

#[test]
fn a_new_ttl_mode_must_be_implemented_explicitly() {
    let err = error(
        "#[contractimpl] impl Test {pub fn f(e:Env){e.deployer().extend_ttl_for_everything();}}",
    );
    assert!(err.contains("unsupported deployer method"), "{err}");
}

#[test]
fn updates_expect_one_executable() {
    let err = error(
        "#[contractimpl] impl Test {pub fn f(e:Env){e.deployer().update_current_contract(1,2);}}",
    );
    assert!(err.contains("one executable"), "{err}");
}

#[test]
fn deployment_accepts_a_prepared_vector_of_constructor_arguments() {
    compile_unverified(&contract("#[contractimpl] impl Test {pub fn f(e:Env,salt:BytesN<32>,h:BytesN<32>,args:Vec<Val>)->Address{e.deployer().with_current_contract(salt).deploy_contract(ContractExecutable::Wasm(h),args)}}")).unwrap();
}

#[test]
fn a_wasm_deployer_requires_a_hash_even_on_the_old_api() {
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env,s:BytesN<32>){let d=e.deployer().with_current_contract(s);d.deploy();}}");
    assert!(err.contains("deploy expects 1"), "{err}");
}

#[test]
fn invoke_contract_result_is_a_type_not_a_const() {
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env,a:Address,n:Symbol,v:Vec<Val>){e.invoke_contract::<1>(&a,&n,v);}}");
    assert!(err.contains("provide result types"), "{err}");
}

#[test]
fn invocation_with_an_unsupported_error_channel_fails_explicitly() {
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env,a:Address,n:Symbol,v:Vec<Val>){e.try_invoke_contract::<u32,u32>(&a,&n,v);}}");
    assert!(err.contains("soroban_sdk::Error"), "{err}");
}

#[test]
fn a_dynamic_key_and_an_integer_observe_the_type_of_the_last_write() {
    model("#[contractimpl] impl Test { pub fn f(e:Env,k:Val) modifies {instance[k],instance[42u32]} ensures{instance[42u32]==Some(true)} {let s=e.storage().instance();s.set(&k,&true);s.set(&42u32,&true);} }");
    let s = r#"#[contractimpl] impl Test {
        pub fn f(e:Env,k:Val)->u32
            reads {instance[42u32]} modifies {instance[k],instance[42u32]}
            requires {true} ensures {result == 9}
        {
            let db=e.storage().instance();
            db.set(&k,&true);
            db.set(&42u32,&9u32);
            db.get::<_,u32>(&42u32).unwrap()
        }
    }"#;
    model(s);
    // k may itself be 42u32. Reversing the writes can make the
    // typed read fail, so the unconditional guarantee must be rejected.
    let swapped = s.replace(
        "db.set(&k,&true);\n            db.set(&42u32,&9u32);",
        "db.set(&42u32,&9u32); db.set(&k,&true);",
    );
    assert!(crate::rejected(&swapped).contains("under the stated preconditions"));
}

#[test]
fn an_untagged_tuple_is_a_vector_key() {
    model("#[contractimpl] impl Test {pub fn f(e:Env,k:u32) modifies {instance[(k,2u32)]} ensures{instance[(k,2u32)]==Some(true)} {e.storage().instance().set(&(k,2u32),&true);}}");
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env,k:u32){e.storage().instance().set(&(k,2u8),&true);}}");
    assert!(err.contains("local"), "{err}");
}

#[test]
fn a_dynamic_collection_keeps_a_distinct_raw_key_type() {
    model("#[contractimpl] impl Test {pub fn f(e:Env,k:Val,n:u32) modifies { instance[k] } ensures { instance[k] == Some(n) } {e.storage().instance().set(&k,&n);}}");
}

#[test]
fn an_assertion_with_a_variable_error_needs_a_constant_contract_code() {
    let msg = error("#[contractimpl] impl Test {pub fn f(a:bool,err:u32){assert!(a,err);}}");
    assert!(msg.contains("expected a contract error code"), "{msg}");
}

#[test]
fn a_typed_invocation_still_needs_a_symbol_and_arguments() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(e:Env,a:Address)->u32{e.invoke_contract::<u32>(&a)}}",
    );
    assert!(msg.contains("expects 3 arguments"), "{msg}");
}

#[test]
fn a_curve_point_keeps_its_sdk_type_when_bound_to_a_local() {
    let src = contract(
        "#[contractimpl] impl Test {pub fn f(e:Env,b:BytesN<64>)->bool{
        let point = Bn254G1Affine::from_bytes(b);
        e.crypto().bn254().g1_is_on_curve(&point)
    }}",
    );
    compile_unverified(&src).unwrap();
}

#[test]
fn matching_storage_width_cannot_turn_an_fp2_into_a_g1_point() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(e:Env,b:BytesN<96>)->bool{
        let fp = Bls12381Fp2::from_bytes(b);
        e.crypto().bls12_381().g1_is_on_curve(&fp)
    }}",
    );
    assert!(msg.contains("Bls12381G1Affine"), "{msg}");
}

#[test]
fn a_scalar_from_one_service_cannot_be_used_in_the_other() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(e:Env,b:U256){
        let scalar = Bn254Fr::from_u256(b);
        e.crypto().bls12_381().fr_inv(&scalar);
    }}",
    );
    assert!(msg.contains("Bls12381Fr"), "{msg}");
}

#[test]
fn point_constructors_require_the_exact_width() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(b:BytesN<32>){
        Bls12381G2Affine::from_bytes(b);
    }}",
    );
    assert!(msg.contains("BytesN(192)"), "{msg}");
}

#[test]
fn curve_constructors_do_not_ignore_extra_arguments() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(b:BytesN<32>){
        Bn254Fr::from_bytes(b, b);
    }}",
    );
    assert!(msg.contains("from_bytes"), "{msg}");
}

#[test]
fn array_constructors_need_the_contract_environment() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(){
        Bn254Fp::from_array(0,&[0;32]);
    }}",
    );
    assert!(msg.contains("expected the contract's Env"), "{msg}");
}

#[test]
fn unsupported_bn254_group_methods_do_not_select_a_different_family() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(e:Env,b:BytesN<128>){
        let p=Bn254G2Affine::from_bytes(b);
        e.crypto().bn254().g2_mul(&p,&p);
    }}",
    );
    assert!(msg.contains("unsupported bn254 method g2_mul"), "{msg}");
}

#[test]
fn byte_wrappers_cannot_impersonate_a_scalar() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(b:BytesN<64>){
        Bn254G1Affine::from_bytes(b).to_u256();
    }}",
    );
    assert!(msg.contains("to_u256"), "{msg}");
}

#[test]
fn a_scalar_cannot_use_a_point_constructor() {
    let msg = error(
        "#[contractimpl] impl Test {pub fn f(e:Env){
        Bn254Fr::from_array(&e,&[0;32]);
    }}",
    );
    assert!(msg.contains("from_array"), "{msg}");
}

#[test]
fn crypto_imports_check_the_service_namespace() {
    let msg = error(
        "use soroban_sdk::crypto::bn254::Bls12381Fr; #[contractimpl] impl Test{pub fn f(){}}",
    );
    assert!(msg.contains("expected a function"), "{msg}");
}

#[test]
fn operators_cannot_cross_wrapper_families_or_guess_an_unsupported_method() {
    for (code, reason) in [
        ("pub fn f(a:Bn254Fr){let _= -a;}", "negation is unavailable"),
        (
            "pub fn f(a:Bn254G2Affine){let _= -a;}",
            "negation is unavailable",
        ),
        (
            "pub fn f(a:Bls12381Fp){let _=a.clone()+a;}",
            "invalid operation",
        ),
        (
            "pub fn f(a:Bls12381G1Affine,b:Bn254Fr){let _=a*b;}",
            "Bls12381Fr",
        ),
        (
            "pub fn f(a:Bn254G1Affine,b:Bls12381Fr){let _=a*b;}",
            "Bn254Fr",
        ),
        (
            "pub fn f(a:Bls12381G2Affine,b:Bls12381G2Affine){let _=a*b;}",
            "Bls12381Fr",
        ),
    ] {
        let msg = error(&format!("#[contractimpl] impl Test {{ {code} }}"));
        assert!(msg.contains(reason), "{code}: {msg}");
    }
}

#[test]
fn optional_sdk_entry_points_do_not_change_ordinary_service_rules() {
    model(
        r#"use soroban_sdk::address_payload::AddressPayload as Raw;
      #[contractimpl] impl Test {
        pub fn read(e:Env,b:BytesN<32>)->Address reads{} {
            let data:Raw=Raw::ContractIdHash(b);
            data.to_address(&e)
        }
        pub fn extract(b:Address)->Option<BytesN<32>> reads{} {
           match Raw::from_address(&b)? {
               Raw::AccountIdPublicKeyEd25519(key)=>Some(key),
               Raw::ContractIdHash(_)=>None
           }
        }
      }"#,
    );
    for (expr, reason) in [
        (
            "let p=a.to_payload().unwrap();e.storage().instance().set(&1u32,&p);",
            "AddressPayload is local",
        ),
        (
            "let p=a.to_payload().unwrap();let _=match p{AddressPayload::Other(x)=>true,_=>false};",
            "AddressPayload variant",
        ),
        ("let _=AddressPayload::ContractIdHash(4u32);", "BytesN"),
        ("let _=Address::from_payload(&e,k);", "AddressPayload"),
        (
            "let _=AddressPayload::from_address(&a).unwrap().to_address();",
            "expects 1",
        ),
        (
            "let _=e.crypto().secp256k1_recover(&k,&sig,0);",
            "digest from",
        ),
        (
            "let _=e.crypto_hazmat().sha256(&Bytes::new(&e));",
            "unsupported crypto_hazmat",
        ),
        (
            "let _=e.crypto_hazmat().poseidon_permutation(&k);",
            "expects 8",
        ),
        (
            "let _=e.crypto().poseidon2_permutation(&k);",
            "unsupported crypto",
        ),
    ] {
        let err=error(&format!("use soroban_sdk::address_payload::AddressPayload;#[contractimpl] impl Test{{pub fn check(e:Env,a:Address,k:BytesN<32>,sig:BytesN<64>){{{expr}}}}}"));
        assert!(err.contains(reason), "{expr} {err}");
    }
}

#[test]
fn allocated_bytes_are_a_separate_copy() {
    model(
        r#"extern crate alloc;
    #[contractimpl]impl Test{
      pub fn first(e:Env)->bool ensures{result}{
        let data=Bytes::from_slice(&e,&[2u8,4]);
        let mut out:alloc::vec::Vec<u8>=data.to_alloc_vec();
        out[0]=9;
        out.push(6);
        data.len()==2&&data.first()==Some(2u8)&&out[0]==9&&out.len()==3
      }
    }"#,
    );
}

#[test]
fn old_sdk_effects_still_require_matching_payloads_and_order() {
    let body = r#"#[contractimpl] impl Test {
        pub fn log(e:Env,n:u32)
            emits { e.events().publish((n,true),n), e.events().publish((),true) }
        {
            let topics=(n,true);
            e.events().publish(topics,n);
            let empty=();
            e.events().publish(empty,true);
        }
    }"#;
    model(body);
    for wrong in [
        body.replace("publish(topics,n)", "publish(topics,0u32)"),
        body.replace("let topics=(n,true)", "let topics=(true,n)"),
        body.replace("publish(empty,true)", "publish(empty,false)"),
        body.replace("e.events().publish(empty,true);", ""),
    ] {
        let failure = crate::rejected(&wrong);
        assert!(failure.contains("emits"), "{failure}");
    }
}

#[test]
fn legacy_effects_do_not_bypass_the_typed_or_pure_boundaries() {
    for (statement, expected) in [
        ("e.events().publish(1u32, true)", "topic tuple"),
        ("e.events().publish(())", "publish expects 2"),
        (
            "e.deployer().with_current_contract(s).future_deploy(s)",
            "unsupported deployment operation",
        ),
        (
            "e.deployer().with_current_contract(s).deploy(1u32)",
            "BytesN",
        ),
        (
            "e.deployer().with_current_contract(s).deploy_v2(s)",
            "deploy_v2 expects 2",
        ),
        ("e.prng().u64_in_range(4u64)", "u64 range"),
        ("e.prng().u64_in_range::<u64>(1..2)", "PRNG"),
    ] {
        let err = error(&format!(
            "#[contractimpl] impl Test {{pub fn f(e:Env,s:BytesN<32>){{{statement};}}}}"
        ));
        assert!(err.contains(expected), "{statement}: {err}");
    }
    let err=error("#[contractimpl] impl Test {pub fn f(e:Env) ensures { {e.events().publish((),true);true} } {}}");
    assert!(err.contains("pure"), "{err}");
}
