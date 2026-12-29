use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{
    compile, compile_unverified,
    verifier::{verify, Contract},
};

fn generation_error(body: &str) -> String {
    compile(&contract(body), true)
        .err()
        .expect("invalid projection accepted")
}

#[test]
fn replay_rejects_extra_specifications() {
    let m = compile(&contract("#[contract] pub fn show() reads {} {}"), true).unwrap();
    let spec = m.checks.unwrap().contracts;
    let mut forged: Vec<Contract> =
        serde_json::from_value(serde_json::to_value(&spec).unwrap()).unwrap();
    forged.extend(spec);
    let err = verify(&m.wasm, &forged, None).unwrap_err().to_string();
    assert!(err.contains("single typed module"));
}

#[test]
fn replay_rejects_mixed_obligations() {
    let m = compile(&contract("#[contract] pub fn show() reads {} {}"), true).unwrap();
    let mut spec = serde_json::to_value(m.checks.unwrap().contracts).unwrap();
    spec[0]["args"] = serde_json::json!(["hidden"]);
    let bad: Vec<Contract> = serde_json::from_value(spec).unwrap();
    let err = verify(&m.wasm, &bad, None).unwrap_err().to_string();
    assert!(err.contains("mixed contract"));
}

#[test]
fn code_and_declarations_are_bound_to_the_replay_input() {
    let s = "#[contract] pub fn inc(x:u32)->u32 ensures { result==x+1 } { x+1 }";
    let m = compile(&contract(s), true).unwrap();
    let other = compile_unverified(&contract(&s.replace("x+1", "x+2"))).unwrap();
    let e = verify(&other.wasm, &m.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(e.contains("differs from the canonical module"));
}

#[test]
fn a_loop_cannot_enter_replay_via_an_unverified_build() {
    let s = contract("#[contract] pub fn spin(x:bool) reads {} {while x{}}");
    let m = compile_unverified(&s).unwrap();
    let bad: Vec<Contract> = serde_json::from_value(serde_json::json!([{
        "name":"soroban","args":[],"keys":[],"clauses":[],"typed":s
    }]))
    .unwrap();
    let err = verify(&m.wasm, &bad, None).unwrap_err().to_string();
    assert!(err.contains("finite loop bound"), "{err}");
}

#[test]
fn a_declared_precondition_must_exclude_checked_overflow() {
    let s = r#"#[contract] pub fn pay(x:u32)->u32
        requires { x < u32::MAX }
        ensures { result == x+1 }
        { x+1 }"#;
    let proof = model(s);
    assert!(proof.contains("requires"));
    assert!(proof.contains("v0 + 1"));
}

#[test]
fn separate_branch_theorems_prove_both_allocations() {
    let s = r#"#[contract] pub fn split(y:bool,n:u32)->u32
        ensures { result == n }
        { let left=if y {n} else {0}; let right=if y {0} else {n}; left+right }"#;
    let proof = model(s);
    assert!(proof.contains("claim_split_0_path_0"));
    assert!(proof.contains("claim_split_0_path_1"));
}

#[test]
fn the_projection_budget_bounds_expression_growth() {
    let body = "let next = next+next;".repeat(12);
    let e = generation_error(&format!(
        "#[contract] pub fn magnify(next:u32)->u32 ensures {{ result == next }} {{ {body} next }}"
    ));
    assert!(e.contains("expression exceeds projection limit"), "{e}");
}

#[test]
fn the_symbolic_budget_bounds_calls_across_functions() {
    let mut s = String::from("fn double0(){}");
    for i in 1..=15 {
        let f = i - 1;
        s += &format!(" fn double{i}(){{ double{f}(); double{f}(); }}");
    }
    s += " #[contract] pub fn count() reads {} {double15();}";
    assert!(generation_error(&s).contains("symbolic instruction limit"));
}

#[test]
fn host_functions_can_have_explicit_effect_frames() {
    let s = r#"#[contract] pub fn extend()
        uses { extend_current_contract_instance_and_code_ttl }
        { env::extend_ttl(100,200); }"#;
    assert!(model(s).contains("extend"));
}

#[test]
fn ledger_observations_are_stable_within_a_call() {
    let s = r#"#[contract] pub fn state()->(u32,u32,BytesN<32>)
        ensures { result.0 == ledger::protocol_version() }
        ensures { result.1 == ledger::max_live_until_ledger() }
        ensures { result.2 == ledger::network_id() }
        { (ledger::protocol_version(), ledger::max_live_until_ledger(), ledger::network_id()) }"#;
    assert!(model(s).contains("state"));
}

#[test]
fn a_conditional_authorization_is_checked_on_each_successful_path() {
    let s = r#"#[contract] pub fn choose(x:bool, owner:Address)
        requires_auth { owner }
        { if x { owner.require_auth(); } else { owner.require_auth(); } }"#;
    assert!(model(s).contains("choose"));
}

#[test]
fn a_failed_postcondition_presents_symbolic_addresses_and_concrete_inputs() {
    let s = r#"#[contract] pub fn check(a: Address,b: Address,flag:bool,hidden:Bytes)->i32
        ensures { a == b }
        { if flag {-1} else {1} }"#;
    let message = proof_error(s);
    assert!(message.contains("Verification failed"));
    assert!(message.contains("address #"));
    assert!(message.contains("flag"));
    assert!(message.contains("result"));
    assert!(!message.contains("hidden"));
}

#[test]
fn a_private_helper_cannot_claim_a_public_postcondition() {
    let error = diagnostic(r#"fn helper() ensures { true } {} #[contract] pub fn f(){}"#);
    assert!(error.contains("public entry"), "{error}");
}

#[test]
fn clauses_must_use_known_names() {
    let error = diagnostic(r#"#[contract] pub fn a() verifies { true } {}"#);
    assert!(error.contains("unknown, empty or repeated"), "{error}");
}

#[test]
fn each_postcondition_requires_a_single_expression() {
    let error = diagnostic(r#"#[contract] pub fn a() ensures { true,false } {}"#);
    assert!(error.contains("expects 1 arguments"), "{error}");
}

#[test]
fn frames_reject_unknown_storage() {
    let error = diagnostic(r#"#[contract] pub fn a() reads {Missing} {}"#);
    assert!(error.contains("unknown storage Missing"), "{error}");
}

#[test]
fn frame_indices_require_a_table() {
    let error = diagnostic(r#"#[instance] static X:u32; #[contract] pub fn a() reads {X[0]} {}"#);
    assert!(error.contains("index requires a Table"), "{error}");
}

#[test]
fn events_must_be_declared() {
    let error = diagnostic(r#"#[contract] pub fn a() emits { true } {}"#);
    assert!(
        error.contains("expects an event or a contract call"),
        "{error}"
    );
}

#[test]
fn an_auth_check_is_not_a_signature_check() {
    let error = diagnostic(r#"#[contract] pub fn a(x:Address) validates {x.require_auth()} {}"#);
    assert!(
        error.contains("expects a signature verification call"),
        "{error}"
    );
}

#[test]
fn uses_requires_a_host_operation() {
    let error = diagnostic(r#"#[contract] pub fn a() uses { 1 } {}"#);
    assert!(error.contains("expects a host function"), "{error}");
}

#[test]
fn a_postcondition_cannot_write_storage() {
    let error = diagnostic(
        r#"#[instance] static X:u32; #[contract] pub fn a() ensures { X.set(1) == () } {}"#,
    );
    assert!(error.contains("pure specification"), "{error}");
}

#[test]
fn a_clause_cannot_call_untrusted_code() {
    let error =
        diagnostic(r#"#[contract] pub fn a(x:Address) ensures { token::balance(x,x)>0 } {}"#);
    assert!(error.contains("pure specification"), "{error}");
}

#[test]
fn a_postcondition_cannot_change_a_local() {
    let error = diagnostic(r#"#[contract] pub fn a() ensures { { let x=true; x } } {}"#);
    assert!(error.contains("pure specification"), "{error}");
}

#[test]
fn a_response_only_exists_for_a_declared_call() {
    let error = diagnostic(r#"#[contract] pub fn a() ensures { response(0)==1 } {}"#);
    assert!(error.contains("earlier calls clause"), "{error}");
}

#[test]
fn a_response_may_not_be_used_before_its_invocation() {
    let error = generation_error(
        r#"#[contract] pub fn a(x:Address) calls { token::balance(x,x) } ensures { response(0)==1 } {}"#,
    );
    assert!(error.contains("missing external response"), "{error}");
}

#[test]
fn conditional_responses_must_be_bound_to_an_executed_path() {
    let error = proof_error(
        r#"#[contract] pub fn a(x:Address,ok:bool) calls { token::balance(x,x) } ensures { response(0)==1 } {if ok {token::balance(x,x);} }"#,
    );
    assert!(
        error.contains("response(0) is used on a path without its call"),
        "{error}"
    );
}

#[test]
fn a_verified_entry_requires_an_obligation() {
    let error = generation_error(r#"#[contract] pub fn a() {}"#);
    assert!(error.contains("needs a specification"), "{error}");
}

#[test]
fn recursive_helpers_do_not_bypass_symbolic_limits() {
    let error = generation_error(r#"fn h(){ h() } #[contract] pub fn a() reads {} { h(); }"#);
    assert!(error.contains("recursive or deeply nested"), "{error}");
}

#[test]
fn raw_storage_calls_cannot_bypass_the_declared_frame() {
    let error =
        generation_error(r#"#[contract] pub fn a() reads {} {host::put_contract_data(1,2,0);}"#);
    assert!(error.contains("use a typed"), "{error}");
}

#[test]
fn memory_writes_are_excluded_from_the_proof_boundary() {
    let error = generation_error(
        r#"#[contract] pub fn a() reads {} {host::bytes_new_from_linear_memory(0,5);}"#,
    );
    assert!(error.contains("bytes_new_from_linear_memory"), "{error}");
}

#[test]
fn impossible_obligations_do_not_pass_vacuously() {
    let error = proof_error(r#"#[contract] pub fn a() reads {} { fail!(1); }"#);
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_declared_precondition_cannot_allow_overflow() {
    let error = proof_error(
        r#"#[contract] pub fn a(x:u32)->u32 requires { true } ensures { result==x+1 } { x+1 }"#,
    );
    assert!(error.contains("under the stated preconditions"), "{error}");
}

#[test]
fn authorization_must_happen_before_effects() {
    let error = proof_error(
        r#"#[instance] static X:u32; #[contract] pub fn a(x:Address) requires_auth {x} modifies {X} {X.set(1);x.require_auth();}"#,
    );
    assert!(error.contains("authorization must precede"), "{error}");
}

#[test]
fn authorization_must_be_requested_from_the_expected_party() {
    let error = proof_error(
        r#"#[contract] pub fn a(x:Address,y:Address) requires_auth {x} {y.require_auth();}"#,
    );
    assert!(error.contains("requires_auth"), "{error}");
}

#[test]
fn an_undeclared_storage_write_is_rejected() {
    let error =
        proof_error(r#"#[instance] static X:u32; #[contract] pub fn a() reads {} { X.set(1); }"#);
    assert!(error.contains("undeclared modifies"), "{error}");
}

#[test]
fn a_storage_frame_binds_the_actual_key() {
    let error = proof_error(
        r#"#[persistent] static T:Table<Address,u32>; #[contract] pub fn a(x:Address,y:Address) modifies {T[x]} {T.set(y,42);}"#,
    );
    assert!(error.contains("modifies"), "{error}");
}

#[test]
fn an_explicit_empty_read_frame_prohibits_reads() {
    let error =
        proof_error(r#"#[instance] static X:u32; #[contract] pub fn a() reads {} { X.get(); }"#);
    assert!(error.contains("reads"), "{error}");
}

#[test]
fn the_order_of_observed_contract_calls_matters() {
    let error = proof_error(
        r#"#[contract] pub fn a(x:Address) calls { token::symbol(x), token::name(x) } { token::name(x);token::symbol(x); }"#,
    );
    assert!(error.contains("calls"), "{error}");
}

#[test]
fn signature_verification_is_not_a_noop() {
    let error = proof_error(
        r#"#[contract] pub fn a(k:BytesN<32>,s:BytesN<64>) validates {crypto::ed25519_verify(k,k,s)} {}"#,
    );
    assert!(error.contains("validates"), "{error}");
}

#[test]
fn the_declared_event_must_have_the_actual_payload() {
    let error = proof_error(
        r#"#[contractevent] struct Set{n:u32} #[contract] pub fn a() emits {Set(2)} {Set::publish(1);}"#,
    );
    assert!(error.contains("emits"), "{error}");
}

#[test]
fn a_forged_result_is_not_a_valid_event() {
    let error = proof_error(
        r#"#[contractevent] struct Set{n:u32} #[contract] pub fn a()->u32 emits {Set(result)} {Set::emit(3);2}"#,
    );
    assert!(error.contains("emits"), "{error}");
}

#[test]
fn an_undefined_division_in_a_clause_is_a_problem() {
    let error = proof_error(r#"#[contract] pub fn a()->u32 ensures {result==0/0} {1}"#);
    assert!(
        error.contains("ensures") && error.contains("Line "),
        "{error}"
    );
    assert!(
        error.contains("undefined specification expression"),
        "{error}"
    );
}

#[test]
fn host_error_paths_cannot_prove_arbitrary_properties() {
    let error =
        proof_error(r#"#[contract] pub fn a(err:Error) reads {} {host::fail_with_error(err);}"#);
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn different_wire_types_cannot_satisfy_the_same_named_call() {
    let s = r#"#[contractclient] trait Before { fn issue(x:u32); }
        #[contractclient] trait After { fn issue(x:i32); }
        #[contract] pub fn mint(token:Address)
        calls { Before::issue(token,1) }
        { After::issue(token,1); }"#;
    let err = proof_error(s);
    assert!(err.contains("calls"), "{err}");
}

#[test]
fn a_plain_argument_cannot_satisfy_a_call_declaration() {
    let error = diagnostic("#[contract] pub fn f(x:u32) calls {x} {}");
    assert!(error.contains("expects a call"), "{error}");
}

#[test]
fn wasm_memory_cannot_be_shadowed_by_an_export() {
    let error = diagnostic("#[contract] pub fn memory() {}");
    assert!(error.contains("reserved contract entry"), "{error}");
}

#[test]
fn optional_effects_commit_in_order_even_when_the_first_is_absent() {
    model(
        r#"
        #[contractevent(step)] struct Step { amount: u32 }
        #[contract] pub fn change(owner:Address, x:bool, y:bool)
            requires_auth { if x || y { owner } }
            emits { if x { Step(1) }, if y { Step(2) }, Step(3) }
        {
            if x || y {owner.require_auth();}
            if x {Step::emit(1);}
            if y {Step::emit(2);}
            Step::emit(3);
        }"#,
    );
}

#[test]
fn a_conditional_effect_cannot_hide_an_extra_event() {
    let reason = proof_error(
        r#"
        #[contractevent(step)] struct Step { n:u32 }
        #[contract] pub fn change(ok:bool)
            emits { if ok { Step(1) } }
        { Step::emit(1); }"#,
    );
    assert!(reason.contains("emits"));
}

#[test]
fn a_guarded_write_cannot_be_enabled_on_the_wrong_branch() {
    let reason = proof_error(
        r#"
        #[instance] static X:u32;
        #[contract] pub fn change(ok:bool) modifies { if ok { X } }
        { if !ok { X.set(1); } }"#,
    );
    assert!(reason.contains("modifies"));
}

#[test]
fn a_batch_authenticates_once_and_emits_one_event_per_address() {
    model(
        r#"
        #[contractevent(admit)] struct Admission { account: Address, index: u32 }
        #[persistent] static Members: Table<Address,bool>;
        #[contract] pub fn grant(admin:Address, accounts:Vec<Address>)
            requires_auth { admin }
            modifies { #[bounded(4)] for i in 0..accounts.len() { Members[accounts[i]] } }
            emits { #[bounded(4)] for i in 0..accounts.len() { Admission(accounts[i],i) } }
            traps_if { accounts.len()>4 }
        {
            admin.require_auth();
            #[bounded(4)] for i in 0..accounts.len() {
                Members.set(accounts[i],true);
                Admission::emit(accounts[i],i);
            }
        }"#,
    );
}

#[test]
fn batch_claims_check_arg_values_on_every_iteration() {
    let reason = proof_error(
        r#"
        #[contractevent(step)] struct Step { n:u32 }
        #[contract] pub fn record(count:u32)
            emits { #[bounded(3)] for i in 0..count { Step(i) } }
        { #[bounded(3)] for i in 0..count { Step::emit(0); } }"#,
    );
    assert!(reason.contains("emits"), "{reason}");
}

#[test]
fn an_effect_loop_bound_cannot_truncate_a_longer_successful_trace() {
    let reason = proof_error(
        r#"
        #[contractevent(step)] struct Step { n:u32 }
        #[contract] pub fn record(count:u32)
            emits { #[bounded(2)] for i in 0..count { Step(i) } }
        { #[bounded(3)] for i in 0..count { Step::emit(i); } }"#,
    );
    assert!(reason.contains("exceeds the stated bound"), "{reason}");
}

#[test]
fn an_absent_slot_cannot_be_assumed_present_while_checking_requires() {
    let reason = proof_error(
        r#"
        #[instance] static X: u32;
        #[contract] pub fn read() -> u32 requires { X == 0 } ensures { result == 0 } { X.get() }"#,
    );
    assert!(
        reason.contains("under the stated preconditions"),
        "{reason}"
    );
}

#[test]
fn a_precondition_must_define_its_own_access_to_old_state() {
    let reason = proof_error(
        r#"
        #[instance] static Admin: Address;
        #[contract] pub fn admin(x: Address) -> Address
        requires { old(Admin) == x } ensures { result == x } {Admin.get()}"#,
    );
    assert!(
        reason.contains("undefined specification expression"),
        "{reason}"
    );
}

#[test]
fn an_explicit_presence_test_makes_the_precondition_total() {
    model(
        r#"
        #[instance] static Admin: Address;
        #[contract] pub fn admin(x: Address) -> Address
        requires { Admin.has() && old(Admin)==x } ensures { result == x } {Admin.get()}"#,
    );
}

#[test]
fn a_trace_cannot_have_an_empty_conditional_block() {
    let error = diagnostic(r#"#[contract] pub fn f() requires_auth { if true {} } {}"#);
    assert!(error.contains("needs an effect"), "{error}");
}

#[test]
fn a_trace_does_not_bind_locals() {
    let error = diagnostic(r#"#[contract] pub fn f() emits { if true { let x=0; } } {}"#);
    assert!(error.contains("without local bindings"), "{error}");
}

#[test]
fn conditional_effects_are_listed_separately() {
    let error = diagnostic(r#"#[contract] pub fn f() calls { if true {} else {} } {}"#);
    assert!(error.contains("a separate if"), "{error}");
}

#[test]
fn trace_conditions_may_not_depend_on_hidden_effects() {
    let error = diagnostic(
        r#"fn hidden()->bool {true} #[contract] pub fn f() requires_auth { if hidden() {} } {}"#,
    );
    assert!(error.contains("pure effect condition"), "{error}");
}

#[test]
fn an_effect_loop_requires_an_exclusive_range() {
    let error =
        diagnostic(r#"#[contract] pub fn f() calls { #[bounded(2)] for i in 0..=1 {} } {}"#);
    assert!(error.contains("for i in 0..count"), "{error}");
}

#[test]
fn effect_indices_are_zero_based() {
    let error = diagnostic(r#"#[contract] pub fn f() calls { #[bounded(2)] for i in 1..2 {} } {}"#);
    assert!(error.contains("fresh index"), "{error}");
}

#[test]
fn an_effect_index_cannot_shadow_an_input() {
    let error =
        diagnostic(r#"#[contract] pub fn f(i:u32) calls { #[bounded(2)] for i in 0..2 {} } {}"#);
    assert!(error.contains("fresh index"), "{error}");
}

#[test]
fn an_effect_loop_cannot_lack_a_bound() {
    let error = diagnostic(r#"#[contract] pub fn f() calls { for i in 0..2 {} } {}"#);
    assert!(error.contains("positive #[bounded(N)]"), "{error}");
}

#[test]
fn the_number_of_effects_must_be_pure() {
    let error = diagnostic(
        r#"fn n()->u32{2} #[contract] pub fn f() calls { #[bounded(2)] for i in 0..n() {} } {}"#,
    );
    assert!(error.contains("pure effect count"), "{error}");
}

#[test]
fn a_trace_argument_cannot_invoke_an_unlisted_helper() {
    let error = diagnostic(
        r#"fn n()->u32{2} #[contractevent(step)] struct Step {id:u32} #[contract] pub fn f() emits { Step(n()) } {}"#,
    );
    assert!(error.contains("pure specification"), "{error}");
}

#[test]
fn a_view_can_abstract_a_ledger_read_in_old_and_current_state() {
    model(
        r#"
        #[persistent] static Balances:Table<Address,i128>;
        #[view] fn available(a:Address)->i128 {
            let amount = Balances.get_or(a,0);
            amount
        }
        #[view] fn total(a:Address)->i128 { available(a) }
        #[contract] pub fn change(a:Address)
            modifies { Balances[a] }
            ensures { total(a) == old(total(a))+1 }
        {Balances.set(a,total(a)+1);}"#,
    );
}

#[test]
fn explicit_collection_calls_keep_the_same_effects_and_view_rules() {
    model(
        r#"
        #[view] fn size(v:Vec<u32>)->u32 { host::vec_len(v) }
        #[contract] pub fn length(v:Vec<u32>)->u32
            uses { host::vec_len(v) }
            ensures { result == size(v) }
        { v.len() }"#,
    );
    let reason = diagnostic(
        "#[view] fn edit(b:Bytes)->Bytes { host::bytes_pop(b) } #[contract] pub fn run(){}",
    );
    assert!(reason.contains("can only read state"), "{reason}");
}

#[test]
fn a_view_cannot_hide_a_storage_mutation() {
    let reason = diagnostic(
        "#[instance] static X:u32; #[view] fn fake(){ X.set(1); } #[contract] pub fn show(){}",
    );
    assert!(reason.contains("can only read state"));
}

#[test]
fn a_view_cannot_call_a_helper_that_was_not_checked_for_effects() {
    let reason =
        diagnostic("fn helper(){} #[view] fn proxy(){helper();} #[contract] pub fn show(){}");
    assert!(reason.contains("can only read state"));
}

#[test]
fn a_quantified_postcondition_catches_a_missing_batch_write() {
    let error = proof_error(
        r#"
        #[persistent] static Enrolled: Table<Address,bool>;
        #[contract] pub fn admit(users:Vec<Address>)
            requires { #[bounded(4)] for i in 0..users.len() { users.try_get(i).is_ok() } }
            modifies { Enrolled }
            ensures { #[bounded(4)] for i in 0..users.len() { Enrolled[users[i]] } }
        {
            ensure!(users.len() <= 4, 1);
            if users.len()>0 { Enrolled.set(users[0],true); }
        }"#,
    );
    assert!(error.contains("ensures"), "{error}");
}

#[test]
fn a_quantified_precondition_covers_only_the_live_indices() {
    model(
        r#"
        #[contract] pub fn positive(amounts:Vec<u32>)
            requires { #[bounded(4)] for i in 0..amounts.len() {
                amounts.try_get(i).is_ok() && amounts[i]>0
            } }
        {
            #[bounded(4)] for i in 0..amounts.len() {ensure!(amounts[i]>0,1);}
        }"#,
    );
}

#[test]
fn a_quantified_predicate_is_an_expression() {
    let error = diagnostic(
        "#[contract] pub fn f(n:u32) ensures { #[bounded(2)] for j in 0..n { true; } } {}",
    );
    assert!(error.contains("one predicate per item"));
}

#[test]
fn a_view_cannot_use_an_unbounded_loop_inside_a_claim() {
    let error = diagnostic("#[view] fn v(){while true{}} #[contract] pub fn f() reads {} {}");
    assert!(error.contains("can only read state"), "{error}");
}

#[test]
fn an_undeclared_discriminant_cannot_satisfy_an_enum_precondition() {
    let error = proof_error(
        r#"#[contracttype] enum Mode { Open=2, Closed=3 }
        #[contract] pub fn accept(m:Mode)
        requires { m!=Mode::Open && m!=Mode::Closed } {}"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn an_impossible_union_branch_cannot_supply_a_witness() {
    let error = proof_error(
        r#"#[contracttype] enum Speed { Brisk, Quick }
        #[contract] pub fn accept(m:Speed) -> u32
        ensures { result==1 } {
          match m { Speed::Brisk => fail!(7), Speed::Quick => fail!(8), _ => 1 }
        }"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_matching_method_name_does_not_hide_an_incompatible_response_type() {
    let reason = proof_error(
        r#"#[contractclient] trait Price { fn quote()->u32; }
        #[contractclient] trait Enabled { fn quote()->bool; }
        #[contract] pub fn quote(target:Address)->bool
        calls { Price::quote(target) }
        { Enabled::quote(target) }"#,
    );
    assert!(reason.contains("calls"), "{reason}");
}

#[test]
fn the_prover_models_the_maximum_number_of_enabled_events() {
    let r = model(
        r#"#[contractevent(paid)] struct Paid{to:Address}
        #[contract] pub fn pay(to:Address,yes:bool)
        emits { if yes { Paid(to) } }
        { if yes { Paid::emit(to); } }"#,
    );
    assert!(r.contains("enabled_emits ≤ 1"), "{r}");
    assert!(r.contains("n_emits.new ≤ 1"), "{r}");
}

#[test]
fn mutually_exclusive_writes_to_the_same_trace_position_are_checked_per_path() {
    let r = model(
        r#"#[contractevent(set)] struct Set{key:u32}
        #[contract] pub fn mark(key:u32, right:bool)
        emits { Set(key) }
        { if right { Set::emit(key); } else { Set::emit(key); } }"#,
    );
    assert!(r.contains("protected.new ≡ protected.old"));
}

#[test]
fn unreachable_effects_are_absent_from_the_upstream_model() {
    let r = model(
        r#"#[contractevent(set)] struct Set{key:u32}
        #[contract] pub fn noop() reads {} { if false { Set::emit(0); } }"#,
    );
    assert!(!r.contains("n_emits"), "{r}");
}

#[test]
fn an_authorization_declaration_excludes_unrelated_host_functions() {
    let error = diagnostic(r#"#[contract] pub fn stop() authorizes { ledger::sequence() } {}"#);
    assert!(
        error.contains("expects a contract or account authorization"),
        "{error}"
    );
}

#[test]
fn granting_nothing_cannot_satisfy_an_exact_authorization_declaration() {
    let error = proof_error(
        r#"#[contract] pub fn run(args:Vec<Val>)
      authorizes { env::authorize_as_current_contract(args) } {}"#,
    );
    assert!(error.contains("authorizes"), "{error}");
}

#[test]
fn the_prover_rejects_authority_for_a_substituted_subtree() {
    let error = proof_error(
        r#"#[contract] pub fn run(first:Vec<Val>,second:Vec<Val>)
       authorizes { env::authorize_as_current_contract(first) }
       {env::authorize_as_current_contract(second);}"#,
    );
    assert!(error.contains("authorizes"), "{error}");
}

#[test]
fn an_upgrade_to_a_different_tag_is_rejected() {
    let error = proof_error(
        r#"#[contract] pub fn switch(owner:Address,tag:String)
        uses { deployer::update_current_contract_executable_ref(owner,tag) }
        { deployer::update_current_contract_executable_ref(owner,"other"); }"#,
    );
    assert!(error.contains("uses"), "{error}");
}

#[test]
fn changing_the_delegate_after_checking_the_address_is_rejected() {
    let error = proof_error(
        r#"#[contract] pub fn __check_auth(payload:BytesN<32>,sig:Address,contexts:Vec<Val>)
        authorizes { custom_account::delegate_auth(sig) }
        { custom_account::delegate_auth(env::current_contract_address()); }"#,
    );
    assert!(error.contains("authorizes"), "{error}");
}

#[test]
fn a_compound_guard_binds_the_actual_parameter_in_the_rattle_theorem() {
    let source = r#"#[contract] pub fn check(x:u32,approved:bool)->u32
        ensures {result==7}
        { ensure!(approved && x==7); x }"#;
    assert!(model(source).contains("requires { v0 ≡ 7 }"));
}

#[test]
fn repeated_guard_expressions_do_not_duplicate_theorems() {
    let source = r#"#[contract] pub fn check(x:u32)->u32
        ensures {result==42}
        { let ok=x==42; ensure!(ok && ok); x }"#;
    assert_eq!(model(source).matches("requires { v0 ≡ 42 }").count(), 1);
}

#[test]
fn a_disjunction_does_not_make_its_first_argument_a_precondition() {
    let error = proof_error(
        r#"#[contract] pub fn check(x:u32,approved:bool)->u32
        ensures {result==7} { ensure!(x==7 || approved); x }"#,
    );
    assert!(error.contains("Verification failed"), "{error}");
}

#[test]
fn a_boxed_void_cannot_witness_a_present_option() {
    let error = proof_error(
        r#"#[contract] pub fn first() -> Option<Val>
        ensures {result.is_some()} {Some(().to_val())}"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_dynamic_value_cannot_always_be_wrapped_in_some() {
    let error = proof_error(
        r#"#[contract] pub fn lift(v:Val) -> Option<Val>
        requires {true} ensures {result.is_some()} {Some(v)}"#,
    );
    assert!(error.contains("local guard"), "{error}");
}

#[test]
fn an_error_code_cannot_witness_a_successful_result() {
    let error = proof_error(
        r#"#[contracterror] enum Rejected { Bad=4 }
        #[contract] pub fn grant() -> Result<Val,Error>
        ensures {result.is_ok()} {Ok(Rejected::Bad.to_val())}"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_void_entry_cannot_be_reported_as_a_present_lookup() {
    let error = proof_error(
        r#"#[contract] pub fn first() -> Option<Val>
        ensures {result.is_some()} {let v:Vec<Val>=vec![().to_val()]; v.get(0)}"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_missing_dynamic_value_is_still_a_valid_none() {
    let source = r#"#[contract] pub fn first() -> Option<Val>
        requires {true} ensures {result.is_none()} {let v:Vec<Val>=Vec::new(); v.get(0)}"#;
    model(source);
}

#[test]
fn an_ok_unit_cannot_be_wrapped_as_some_without_checking_for_void() {
    let error = proof_error(
        r#"#[contract] pub fn first(x:Result<(),Error>) -> Option<Result<(),Error>>
        requires {x.is_ok()} ensures {result.is_some()} {Some(x)}"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn wrapping_an_error_result_as_ok_checks_the_actual_tag() {
    let error = proof_error(
        r#"#[contract] pub fn first(x:Result<u32,Error>) -> Result<Val,Error>
        requires {x.is_err()} ensures {result.is_ok()} {Ok(x.to_val())}"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_nested_presence_guard_makes_dynamic_some_total() {
    let source = r#"#[contract] pub fn first(x:Option<u32>) -> Option<Val>
        requires {x.is_some()} ensures {result.is_some()} {Some(x.to_val())}"#;
    model(source);
}

#[test]
fn an_error_inside_an_option_cannot_be_reinterpreted_as_success() {
    let error = proof_error(
        r#"#[contract] pub fn pass(x:Option<Error>) -> Result<Val,Error>
        requires {x.is_some()} ensures {result.is_ok()} {Ok(x.to_val())}"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_bounded_outer_loop_cannot_mask_an_unbounded_inner_loop() {
    let error = generation_error(
        r#"#[contract] pub fn count(n:u32) reads {} {
            #[bounded(3)] for _i in 0..n {
                let mut j=0;
                while j<n {j+=1;}
            }
        }"#,
    );
    assert!(error.contains("finite loop bound"), "{error}");
}

#[test]
fn a_guarded_call_can_supply_a_result_on_the_same_branch() {
    model(
        r#"#[contract] pub fn quote(asset:Address, live:bool) -> i128
        calls { if live { token::balance(asset,asset) } }
        ensures { result == (if live { response(0) } else { 0 }) }
        { if live { token::balance(asset,asset) } else { 0 } }"#,
    );
}

#[test]
fn an_absent_response_is_undefined_even_in_a_tautology() {
    let error = proof_error(
        r#"#[contract] pub fn quote(asset:Address, live:bool)
        calls { if live { token::balance(asset,asset) } }
        ensures { response(0) == response(0) }
        { if live { token::balance(asset,asset); } }"#,
    );
    assert!(error.contains("response(0)"), "{error}");
}

#[test]
fn mutually_exclusive_implementations_can_satisfy_one_result_slot() {
    model(
        r#"#[contract] pub fn quote(asset:Address, other:Address, pick:bool) -> i128
        calls { token::balance(asset, if pick { asset } else { other }) }
        ensures { result == response(0) }
        { if pick { token::balance(asset,asset) } else { token::balance(asset,other) } }"#,
    );
}

#[test]
fn a_skipped_call_does_not_shift_the_declared_response_indices() {
    model(
        r#"#[contract] pub fn quote(asset:Address, other:Address, extra:bool) -> i128
        calls { if extra { token::balance(asset,asset) }, token::balance(asset,other) }
        ensures { result == response(1) }
        { if extra { token::balance(asset,asset); } token::balance(asset,other) }"#,
    );
}

#[test]
fn a_later_response_cannot_be_replaced_by_a_prior_one() {
    let error = proof_error(
        r#"#[contract] pub fn quote(asset:Address, other:Address, extra:bool) -> i128
        calls { if extra { token::balance(asset,asset) }, token::balance(asset,other) }
        ensures { result == response(1) }
        {
            let first = if extra { token::balance(asset,asset) } else { 0 };
            let second = token::balance(asset,other);
            if extra { first } else { second }
        }"#,
    );
    assert!(error.contains("result == response(1)"), "{error}");
}

#[test]
fn an_inactive_call_does_not_inherit_the_next_call_at_that_position() {
    let error = proof_error(
        r#"#[contract] pub fn quote(asset:Address, extra:bool) -> i128
        calls { if extra { token::balance(asset,asset) }, token::balance(asset,asset) }
        ensures { if extra { true } else { result == response(0) } }
        { if extra { token::balance(asset,asset); } token::balance(asset,asset) }"#,
    );
    assert!(error.contains("response(0)"), "{error}");
}

#[test]
fn a_followup_call_can_depend_on_the_first_response() {
    model(
        r#"#[contract] pub fn quote(asset:Address, owner:Address) -> i128
        calls {
            token::balance(asset, owner),
            if response(0) > 0 { token::allowance(asset, owner, asset) }
        }
        ensures { result == (if response(0) > 0 { response(1) } else { 0 }) }
        {
            let held = token::balance(asset, owner);
            if held > 0 { token::allowance(asset, owner, asset) } else { 0 }
        }"#,
    );
}

#[test]
fn a_condition_cannot_read_a_skipped_prior_call() {
    let err = proof_error(
        r#"#[contract] pub fn quote(asset:Address, live:bool)
        calls {
            if live { token::balance(asset, asset) },
            if response(0) > 0 { token::balance(asset, asset) }
        }
        { if live && token::balance(asset, asset) > 0 { token::balance(asset, asset); } }"#,
    );
    assert!(err.contains("response(0) is used on a path"), "{err}");
}

// The source prover must see both arithmetic transitions after accounting
// for a possible alias. The Wasm pass proves the original unsplit rules.
const MOVE: &str = r#"
#[persistent] static Balance:Table<Address,i128>;
#[contract] pub fn send(from:Address, to:Address, n:i128)
    modifies { Balance[from], Balance[to] }
    ensures { from == to || Balance[from] == old(Balance[from]) - n }
    ensures { from == to || Balance[to] == old(Balance[to]) + n }
    ensures { from != to || Balance[from] == old(Balance[from]) }
    ensures { from == to || Balance[from] + Balance[to] == old(Balance[from]) + old(Balance[to]) }
{
    Balance.set(from, Balance.get_or(from,0) - n);
    Balance.set(to, Balance.get_or(to,0) + n);
}
"#;

#[test]
fn address_guards_project_a_debit_credit_self_transfer_and_conservation() {
    let proof = model(MOVE);
    assert!(proof.contains("claim_send_0("), "{proof}");
    assert!(proof.contains("claim_send_1("), "{proof}");
    assert!(proof.contains("claim_send_2("), "{proof}");
    assert!(proof.contains("claim_send_3("), "{proof}");
    assert!(proof.contains(" -ℤ ") && proof.contains(" +ℤ "), "{proof}");
}

#[test]
fn alias_comparisons_work_in_reverse_operand_order() {
    let proof = model(&MOVE.replace("from == to ||", "to == from ||"));
    assert!(proof.contains("claim_send_0("), "{proof}");
    assert!(proof.contains("claim_send_1("), "{proof}");
}

#[test]
fn a_mutated_self_transfer_cannot_hide_behind_the_distinct_account_rules() {
    let invalid = MOVE.replace(
        "from != to || Balance[from] == old(Balance[from])",
        "from != to || Balance[from] == old(Balance[from]) - 1",
    );
    let err = proof_error(&invalid);
    assert!(err.contains("from != to"), "{err}");
    let source = compile(&contract(&invalid), true)
        .unwrap()
        .checks
        .unwrap()
        .rattle_source;
    let claim = source
        .split("claim_send_2(")
        .nth(1)
        .unwrap()
        .split("#[total]")
        .next()
        .unwrap();
    assert!(claim.contains(" -ℤ pos 1"), "{claim}");
}

#[test]
fn the_alias_assumption_is_local_to_one_clause() {
    let wrong = MOVE.replace("from == to || Balance[from] ==", "Balance[from] ==");
    let err = proof_error(&wrong);
    assert!(err.contains("Balance[from] =="), "{err}");
}

#[test]
fn ordinary_disjunctions_do_not_become_unconditional_theorems() {
    let proof = model(
        r#"#[contract] pub fn f(n:u32)->u32 ensures { n == 0 || result == 7 } { if n == 0 { 2 } else { 7 } }"#,
    );
    assert!(!proof.contains("claim_f_"), "{proof}");
}

#[test]
fn an_address_guard_cannot_assume_an_unrelated_numeric_key_is_distinct() {
    let wrong = r#"
        #[persistent] static Count:Table<u32,u32>;
        #[contract] pub fn update(a:Address, b:Address, i:u32, j:u32)
            modifies { Count[i] }
            ensures { a == b || Count[j] == old(Count[j]) }
        {
            Count.set(i, 1);
        }
    "#;
    let err = proof_error(wrong);
    assert!(err.contains("Count[j]"), "{err}");
}

#[test]
fn the_ninth_distinct_address_pair_still_gets_a_wasm_check() {
    let rules = r#"#[contract] pub fn update(
        a:Address,b:Address,c:Address,d:Address,e:Address,n:u32
    )->u32
        ensures { a == b || result == n + 1 }
        ensures { a == c || result == n + 1 }
        ensures { a == d || result == n + 1 }
        ensures { a == e || result == n + 1 }
        ensures { b == c || result == n + 1 }
        ensures { b == d || result == n + 1 }
        ensures { b == e || result == n + 1 }
        ensures { c == d || result == n + 1 }
        ensures { c == e || result == n + 1 }
    { n + 1 }"#;
    let proof = model(rules);
    assert_eq!(proof.matches("pub fn claim_update_").count(), 8, "{proof}");
    assert!(proof.contains("claim_update_7("), "{proof}");
    assert!(!proof.contains("claim_update_8("), "{proof}");
    let err = proof_error(&rules.replace("c == e || result == n + 1", "c == e || result == n + 2"));
    assert!(err.contains("c == e"), "{err}");
}

#[test]
fn an_address_guard_cannot_hide_a_write_to_an_unkeyed_slot() {
    let err = proof_error(
        r#"
        #[instance] static Supply:u32;
        #[contract] pub fn transfer(a:Address, b:Address)
            modifies { Supply }
            ensures { a == b || Supply == old(Supply) }
        { Supply.set(Supply.get_or(0) + 1); }
    "#,
    );
    assert!(err.contains("Supply == old(Supply)"), "{err}");
}

const CONDITIONAL_BALANCE: &str = r#"
#[contract]
pub struct Ledger;
#[contractimpl]
impl Ledger {
    pub fn credit(e: Env, user: Address, amount: i128)
        modifies { persistent[user] }
        ensures { persistent[user] == Some(old(persistent[user]).unwrap_or(0) + amount) }
    {
        let s = e.storage().persistent();
        let starting = if let Some(old_value) = s.get::<_, i128>(&user) {
            s.extend_ttl(&user, 100, 200);
            old_value
        } else {
            0i128
        };
        s.set(&user, &(starting + amount));
    }
}
"#;

#[test]
fn two_idioms_for_the_same_balance_share_a_source_arithmetic_obligation() {
    let conditional = model(CONDITIONAL_BALANCE);
    let fallback = model(&CONDITIONAL_BALANCE.replace(
        "if let Some(old_value) = s.get::<_, i128>(&user) {\n            s.extend_ttl(&user, 100, 200);\n            old_value\n        } else {\n            0i128\n        }",
        "s.get::<_, i128>(&user).unwrap_or(0)",
    ));
    assert!(fallback.contains(" +ℤ "), "{fallback}");
    assert_eq!(conditional, fallback);
}

#[test]
fn a_different_default_cannot_be_hidden_by_a_lifetime_refresh() {
    let err = proof_error(&CONDITIONAL_BALANCE.replace("0i128", "1i128"));
    assert!(err.contains("old(persistent[user])"), "{err}");
}

#[test]
fn arithmetic_done_inside_the_present_arm_still_has_to_be_proved() {
    let wrong =
        CONDITIONAL_BALANCE.replace("            old_value\n", "            old_value + 1\n");
    let err = proof_error(&wrong);
    assert!(err.contains("old(persistent[user])"), "{err}");
    let claims = compile(&contract(&wrong), true)
        .unwrap()
        .checks
        .unwrap()
        .rattle_source;
    assert!(claims.contains(" +ℤ pos 1"), "{claims}");
}

#[test]
fn pure_combinators_use_fresh_private_slots_and_do_not_change_emitted_locals() {
    let annotated = r#"#[contract] pub fn grow(x:Option<u32>)->Option<u32>
        requires { x.is_none_or(|n| n < u32::MAX) }
        ensures { result == x.map(|n|n.saturating_add(1)) }
        ensures { if x.is_some() {result.is_some_and(|v| v>0)}else{result.is_none()} }
        { if let Some(n)=x {Some(n+1)}else{None} }"#;
    model(annotated);
    let plain = r#"#[contract] pub fn grow(x:Option<u32>)->Option<u32>
        reads {} { if let Some(n)=x {Some(n+1)}else{None} }"#;
    assert_eq!(
        compile_unverified(&contract(annotated)).unwrap().wasm,
        compile_unverified(&contract(plain)).unwrap().wasm
    );
    model(
        r#"#[contract] pub fn f(x:Option<u32>)->u32
         ensures {result==old(x.map(|n|n.saturating_add(1)).unwrap_or(0))}
         { x.map(|v|v.saturating_add(1)).unwrap_or(0) }"#,
    );
    let msg = proof_error(
        r#"#[contract] pub fn f(x:Option<u32>)->bool
        ensures {result==x.is_some_and(|n|n>0)} { x.is_some() }"#,
    );
    assert!(msg.contains("f"), "{msg}");
    let msg = diagnostic(
        r#"#[contract] pub fn f(mut a:u32,x:Option<u32>)->bool
        ensures {result==x.is_some_and(|n|{a=n;true})} {true}"#,
    );
    assert!(msg.contains("pure specification"), "{msg}");
}

#[test]
fn contracts_cannot_dereference_an_owned_argument() {
    let msg = diagnostic("#[contract] pub fn f(n:u32)->u32 ensures {result==*n} {n}");
    assert!(msg.contains("unsupported unary operator"), "{msg}");
}

#[test]
fn widened_checked_arithmetic_keeps_its_original_limit_in_the_source_theorem() {
    let compiled = compile(include_str!("../fixtures/fallible.rt"), true).unwrap();
    let checks = compiled.checks.unwrap();
    let theorem = checks
        .rattle_source
        .split("fn claim_reserve_1")
        .nth(1)
        .unwrap()
        .split("fn claim_reserve_2")
        .next()
        .unwrap();
    assert!(
        theorem.contains("requires { (v0 * 3) ≤ 4294967295 }"),
        "{theorem}"
    );
    assert!(theorem.contains("result ≡ (v0 * 3)"), "{theorem}");
    assert!(!theorem.contains("v1"));
}

#[test]
fn predicates_are_not_folded_away_when_they_observe_state() {
    model(
        r#"#[contract] pub fn run(n:u32)->u32
        ensures{result==3}
    {
        let row=[n,2u32,3];
        let mut visits=0u32;
        let _hits=row.iter().filter(|&&v| {visits+=1; v<n}).count();
        visits
    }"#,
    );
    model(
        r#"#[contract] pub fn run(n:u32)->u32
        ensures{result==2}
    {
        let row=[n,2u32,n];
        row.iter().filter(|&&v| v==n).count() as u32 - if n==2 {1} else {0}
    }"#,
    );
    let src = r#"#[contract] pub fn run(n:u32)->u32 reads{} {
        let row=[n,2u32,3];
        #[bounded(2)] row.iter().filter(|&&v| v<n).count()
    }"#;
    assert!(proof_error(src).contains("run"));
}

#[test]
fn required_scalars_share_a_source_input_across_unwrap_and_old_without_losing_the_guard() {
    let contract = r#"
    #[contract] pub struct Reserve;
    #[contractimpl] impl Reserve {
        pub fn debit(e: Env, quantity: i128)
            reads { instance[7u32] }
            modifies { instance[7u32] }
            traps_if { old(instance[7u32]).is_none() }
            ensures { instance[7u32] == Some(old(instance[7u32]).unwrap() - quantity) }
        {
            let s = e.storage().instance();
            let opening: i128 = s.get(&7u32).unwrap();
            s.set(&7u32, &(opening - quantity));
        }
    }"#;
    let theorem = model(contract);
    assert!(
        theorem.contains("claim_debit_0(v0: i128, v1: i128)"),
        "{theorem}"
    );
    assert!(
        theorem.contains("ensures { result ≡ (v0 -ℤ v1) }"),
        "{theorem}"
    );
    let wrong = proof_error(&contract.replace("opening - quantity", "opening + quantity"));
    assert!(wrong.contains("ensures"), "{wrong}");
    let missing =
        proof_error(&contract.replace("s.get(&7u32).unwrap()", "s.get(&7u32).unwrap_or(0)"));
    assert!(
        missing.contains("traps_if") || missing.contains("undefined specification"),
        "{missing}"
    );
}

#[test]
fn an_explicit_default_and_a_required_scalar_read_agree_only_when_present() {
    let contract = r#"
    #[contract] pub struct Reserve;
    #[contractimpl] impl Reserve {
        pub fn balance(e: Env)->i128
            reads { instance[7u32] }
            ensures { result == instance[7u32].unwrap_or(5) }
        {
            e.storage().instance().get(&7u32).unwrap_or(5)
        }
    }"#;
    model(contract);
    let changed = proof_error(&contract.replace("].unwrap_or(5)", "].unwrap_or(0)"));
    assert!(changed.contains("ensures"), "{changed}");
    let missing = proof_error(&contract.replace("].unwrap_or(5)", "].unwrap()"));
    assert!(missing.contains("undefined specification"), "{missing}");
}

#[test]
fn public_error_arguments_constrain_the_tag_but_preserve_the_code() {
    let source = r#"#[contract] pub fn checked(err:Error)->bool
        reads {} ensures {result}
        { !err.to_val().is_object() && err.to_val().get_tag()==3 }"#;
    model(source);
    let impossible = source.replace(
        "!err.to_val().is_object() && err.to_val().get_tag()==3",
        "assert!(err.to_val().is_object()); true",
    );
    let reason = proof_error(&impossible);
    assert!(reason.contains("No successful execution"), "{reason}");
    let wrong = source.replace("get_tag()==3", "get_tag()==3 && err.get_code()==0");
    let reason = proof_error(&wrong);
    assert!(reason.contains("ensures"), "{reason}");
}

#[test]
fn a_returned_val_has_the_same_error_tag_as_its_local_observer() {
    let echo = r#"#[contract] pub fn forward(raw: Val) -> Val
        traps_if { raw.get_tag() == 3 }
        { raw }"#;
    model(echo);
    let reason = proof_error(&echo.replace("== 3", "!= 3"));
    assert!(reason.contains("traps_if"), "{reason}");
    let reason = proof_error(
        r#"#[contract] pub fn reject(raw:Val)->Val
        reads {} { assert!(raw.get_tag()==3); raw }"#,
    );
    assert!(reason.contains("No successful execution"), "{reason}");
    model(
        r#"#[contract] pub fn choose(raw:Val,other:Val,use_raw:bool)->Val
        traps_if { (use_raw && raw.get_tag()==3) || (!use_raw && other.get_tag()==3) }
        { if use_raw { raw } else { other } }"#,
    );
    model(
        r#"#[contract] pub fn select(raw:Val,use_raw:bool)->Val
        traps_if { use_raw && raw.get_tag()==3 }
        { if use_raw { raw } else { Val::from(7u32) } }"#,
    );
}
