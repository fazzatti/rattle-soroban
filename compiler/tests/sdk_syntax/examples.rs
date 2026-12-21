use crate::{model, rejected};
use rattle_soroban::{compile, verifier::verify};

#[test]
fn counter_increment_has_an_arithmetic_claim_in_the_upstream_model() {
    let source = include_str!("../../../examples/verified-counter/counter.rt");
    let module = compile(source, true).unwrap();
    let proof = module.checks.unwrap();
    verify(&module.wasm, &proof.contracts, None).unwrap();
    assert!(
        proof.rattle_source.contains("fn claim_increment_0("),
        "{}",
        proof.rattle_source
    );
    assert!(proof
        .rattle_source
        .contains("fn frame_restricted_increment("));
}

#[test]
fn an_incorrect_increment_shows_the_concrete_absent_key() {
    let source = include_str!("../../../examples/verification-failures/wrong-increment.rt");
    let module = compile(source, true).unwrap();
    let proof = module.checks.unwrap();
    let msg = verify(&module.wasm, &proof.contracts, None)
        .unwrap_err()
        .to_string();
    assert!(msg.contains("Initial count    0 (absent)"), "{msg}");
    assert!(msg.contains("Expected result  1"));
    assert!(msg.contains("Actual result    2"));
    assert!(msg.contains("Final count      2"));
}

#[test]
fn a_missing_auth_call_reports_the_actual_count() {
    let source = include_str!("../../../examples/verification-failures/missing-auth.rt");
    let module = compile(source, true).unwrap();
    let msg = verify(&module.wasm, &module.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(msg.contains("Auth calls"), "{msg}");
    assert!(msg.contains("Call require_auth()"), "{msg}");
}

#[test]
fn a_stored_boolean_must_not_be_reported_as_an_integer() {
    let failure = rejected(
        r#"
    const K:Symbol=symbol_short!("gate");
    #[contractimpl] impl Test {pub fn f(e:Env,enabled:bool)->bool
        reads {instance[K]}
        ensures { result==enabled }
    {e.storage().instance().get(&K).unwrap_or(false)}}"#,
    );
    assert!(failure.contains("false (absent)"), "{failure}");
    assert!(failure.contains("Argument enabled"));
    assert!(failure.contains("true"));
}

#[test]
fn an_incorrect_delete_reports_the_removed_value_as_absent() {
    let failure = rejected(
        r#"
    const K:Symbol=symbol_short!("tag");
    #[contractimpl] impl Test {pub fn f(e:Env)
        reads {instance[K]}
        modifies {instance[K]}
        requires { instance[K].is_some() }
        ensures { instance[K].is_some() }
    {
        let s=e.storage().instance();
        let n:u32=s.get(&K).unwrap();
        s.remove(&K);
    }}"#,
    );
    assert!(failure.contains("Initial tag"), "{failure}");
    assert!(failure.contains("Final tag"));
    assert!(failure.contains("absent"));
}

#[test]
fn a_trap_is_not_reported_as_a_successful_return() {
    let failure = rejected(
        r#"
    #[contractimpl] impl Test {pub fn f(x:bool)->bool
        requires { true }
        ensures { result }
    {assert!(x);true}}"#,
    );
    assert!(failure.contains("trap"), "{failure}");
    assert!(!failure.contains("Expected result"));
}

#[test]
fn a_claim_on_the_wrong_address_shows_the_address_argument() {
    let failure = rejected(
        r#"
    #[contractimpl] impl Test {pub fn f(a:Address,b:Address)->Address
        ensures { result==a }
    {b}}"#,
    );
    assert!(failure.contains("Argument a"), "{failure}");
    assert!(failure.contains("address #"));
}

#[test]
fn the_guarded_effect_model_keeps_the_event_count() {
    let proof = model(
        r#"
    #[contractevent] struct Saved { n:u32 }
    #[contractimpl] impl Test {
        pub fn f(e:Env,n:u32)
           emits { Saved(n) }
        { Saved{n}.publish(&e); }
    }"#,
    );
    assert!(proof.contains("n_emits.new ≡ 1"), "{proof}");
}

#[test]
fn diagnostic_rows_are_suppressed_for_opaque_event_values() {
    let msg=rejected("#[contractevent] struct Name {name:String} #[contractimpl] impl Test { pub fn put(e:Env,v:String) reads {} {Name{name:v}.publish(&e);} }");
    assert!(msg.contains("emits"), "{msg}");
    assert!(!msg.contains("Event Name"));
}

#[test]
fn a_failed_string_contract_does_not_print_a_solver_object_id() {
    let msg = rejected(
        r#"const S:Symbol=symbol_short!("Name");
      #[contractimpl] impl Test { pub fn put(e:Env,expected:String,actual:String)->String
        modifies { instance[S] } ensures { result == expected }
        { e.storage().instance().set(&S,&actual); actual }
    }"#,
    );
    assert!(msg.contains("ensures"), "{msg}");
    assert!(!msg.contains("Expected result"));
    assert!(!msg.contains("Final Name"));
    assert!(msg.contains("Writes"));
}
