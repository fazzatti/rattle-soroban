use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{analyze_source, compile, compile_unverified, verifier::verify};

const EXAMPLE: &str = include_str!("../../../examples/verified-counter/counter.rt");

#[test]
fn grouped_counter_has_the_same_wasm_and_source_obligations_as_inline_rules() {
    let grouped = compile(EXAMPLE, true).unwrap();
    let start = EXAMPLE.find("conditions read_count(").unwrap();
    let end = EXAMPLE.find("#[contractevent").unwrap();
    let inline = EXAMPLE
        .replace(&EXAMPLE[start..end], "")
        .replace(
            "apply { read_count(COUNT) }",
            "reads { instance[COUNT] }\n        ensures { result == old(instance[COUNT]).unwrap_or(0) }",
        )
        .replace(
            "apply { read_count(GUARDED) }",
            "reads { instance[GUARDED] }\n        ensures { result == old(instance[GUARDED]).unwrap_or(0) }",
        );
    assert!(!inline.contains("apply {"));
    let expanded = compile(&inline, true).unwrap();
    assert_eq!(grouped.wasm, expanded.wasm);
    assert_eq!(grouped.wasm, compile_unverified(EXAMPLE).unwrap().wasm);
    let proof = grouped.checks.unwrap();
    let reference = expanded.checks.unwrap();
    assert_eq!(proof.rattle_source, reference.rattle_source);
    verify(&grouped.wasm, &proof.contracts, None).unwrap();
    verify(&grouped.wasm, &reference.contracts, None).unwrap();
}

#[test]
fn a_false_shared_postcondition_reports_both_the_definition_and_application() {
    let source = EXAMPLE.replace(
        "old(instance[key]).unwrap_or(0)",
        "old(instance[key]).unwrap_or(1)",
    );
    let module = compile(&source, true).unwrap();
    let reason = verify(&module.wasm, &module.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(reason.contains("✗ get"), "{reason}");
    assert!(
        reason.contains("read_count(COUNT) applied on line 27"),
        "{reason}"
    );
    assert!(reason.contains("Line 13   ensures"), "{reason}");
    assert!(compile_unverified(&source).is_ok());
}

#[test]
fn a_group_bound_to_a_constant_key_checks_the_same_slot_as_the_method() {
    model(
        r#"
    const KEY: Symbol = symbol_short!("key");
    #[contract] pub struct Counter;
    #[contractimpl] impl Counter {
        pub fn get(e: Env) -> u32
           apply { read_count(KEY) }
        { e.storage().instance().get(&KEY).unwrap_or(0) }
    }
    /// Check the original value of the chosen key.
    conditions read_count(key: Symbol) {
        reads { instance[key] }
        ensures { result == old(instance[key]).unwrap_or(0) }
    }"#,
    );
}

#[test]
fn two_swapped_bindings_are_resolved_in_the_callers_scope_at_once() {
    model("conditions first(x: u32, y: u32,) { ensures { result == x } }
           #[contract] pub fn choose(x:u32, y:u32) -> u32 apply { first(y, x) } ensures { result == y } { y }");
}

#[test]
fn authorization_in_a_group_is_checked_on_the_correct_address() {
    let reason = proof_error(
        "conditions signed(by: Address) { requires_auth { by } }
       #[contract] pub fn check(a:Address,b:Address) apply { signed(a) } { b.require_auth() }",
    );
    assert!(
        reason.contains("requires_auth") && reason.contains("signed(a)"),
        "{reason}"
    );
}

#[test]
fn empty_modifies_in_a_group_rejects_a_write() {
    let reason = proof_error(
        "#[instance] static Count: u32;
        conditions READ_ONLY { modifies {} }
        #[contract] pub fn write() apply { READ_ONLY } { Count.set(1) }",
    );
    assert!(
        reason.contains("READ_ONLY") && reason.contains("modifies"),
        "{reason}"
    );
}

#[test]
fn a_group_and_local_rules_must_not_widen_an_empty_frame() {
    let err = diagnostic(
        "conditions READ_ONLY { modifies {} }
        #[contract] pub fn write() modifies {} apply { READ_ONLY } {}",
    );
    assert!(
        err.contains("repeated") && err.contains("READ_ONLY"),
        "{err}"
    );
}

#[test]
fn shared_requirements_must_still_make_local_guards_succeed() {
    let reason = proof_error(
        "conditions range(n:i32, lo:i32) { requires { n > lo && n <= 7 } }
        #[contract] pub fn test(value:i32) apply { range(value, -3) } { assert!(value > 0); }",
    );
    assert!(
        reason.contains("preconditions") && reason.contains("range(value, -3)"),
        "{reason}"
    );
}

#[test]
fn caller_arguments_cannot_be_captured_accidentally() {
    let err = diagnostic(
        "conditions hidden { ensures { result == x } }
        #[contract] pub fn take(x:u32) -> u32 apply { hidden } { x }",
    );
    assert!(
        err.contains("unknown value x") && err.contains("hidden applied"),
        "{err}"
    );
}

#[test]
fn a_wrong_argument_type_is_rejected_in_the_editor_and_unverified_build() {
    let body = "conditions bounded(n:u32) { requires { n > 0 } }
          #[contract] pub fn pay(amount:i32) apply { bounded(amount) } {}";
    let err = diagnostic(body);
    assert_eq!(err, analyze_source(&contract(body)).unwrap_err());
    assert!(
        err.contains("line 4")
            && err.contains("defined on line 3")
            && err.contains("expected U32, got I32"),
        "{err}"
    );
}

#[test]
fn an_unknown_group_is_an_error_even_without_proofs() {
    let err = diagnostic("#[contract] pub fn f() apply { Missing } {}");
    assert!(err.contains("unknown conditions group Missing"), "{err}");
}

#[test]
fn an_application_needs_exactly_one_reference() {
    let err = diagnostic("#[contract] pub fn f() apply { A, B } {}");
    assert!(err.contains("use apply"), "{err}");
}

#[test]
fn an_application_is_not_an_arbitrary_predicate() {
    let err = diagnostic("#[contract] pub fn f() apply { true } {}");
    assert!(err.contains("use apply"), "{err}");
}

#[test]
fn an_application_cannot_call_a_qualified_path() {
    let err = diagnostic("#[contract] pub fn f() apply { other::Name } {}");
    assert!(err.contains("use apply"), "{err}");
}

#[test]
fn a_missing_group_argument_has_an_arity_error() {
    let err = diagnostic(
        "conditions greater(x:u32) { requires { x > 3 } }
        #[contract] pub fn f() apply { greater } {}",
    );
    assert!(err.contains("expects 1") && err.contains("got 0"), "{err}");
}

#[test]
fn arbitrary_expressions_cannot_change_the_state_seen_by_group_arguments() {
    let err = diagnostic(
        "conditions greater(x:u32) { requires { x > 3 } }
        #[contract] pub fn f(x:u32) apply { greater(x+1) } {}",
    );
    assert!(
        err.contains("method parameter, constant or literal"),
        "{err}"
    );
}

#[test]
fn an_out_of_scope_argument_is_rejected() {
    let err = diagnostic(
        "conditions greater(x:u32) { requires { x > 3 } }
        #[contract] pub fn f() apply { greater(later) } {let later = 5;}",
    );
    assert!(
        err.contains("method parameter, constant or literal"),
        "{err}"
    );
}

#[test]
fn duplicate_parameters_are_rejected_at_declaration() {
    let error = diagnostic(
        "conditions shared(x:u32,x:u32) { reads {} }
        #[contract] pub fn f() reads {} {}",
    );
    assert!(
        error.contains("duplicate or reserved condition parameter"),
        "{error}"
    );
}

#[test]
fn a_group_cannot_shadow_result() {
    let error = diagnostic("conditions shared(result:u32) { reads {} }");
    assert!(
        error.contains("reserved condition parameter result"),
        "{error}"
    );
}

#[test]
fn an_undefined_type_is_rejected_even_in_an_unused_group() {
    let error = diagnostic("conditions shared(n:NoSuchType) { reads {} }");
    assert!(
        error.contains("condition parameter n") && error.contains("NoSuchType"),
        "{error}"
    );
}

#[test]
fn groups_share_the_file_declaration_namespace() {
    let error = diagnostic("conditions check { reads {} } #[contract] pub fn check() {}");
    assert!(
        error.contains("duplicate or reserved declaration check"),
        "{error}"
    );
}

#[test]
fn an_empty_group_cannot_satisfy_the_proof_requirement() {
    let error = diagnostic("conditions shared {} #[contract] pub fn f() apply { shared } {}");
    assert!(error.contains("needs at least one rule"), "{error}");
}

#[test]
fn an_invalid_rule_is_rejected_even_if_no_method_references_it() {
    let error = diagnostic("conditions shared { readds {} }");
    assert!(error.contains("readds is unknown"), "{error}");
}

#[test]
fn groups_cannot_apply_themselves_or_other_groups() {
    let error = diagnostic("conditions group { apply { group } }");
    assert!(error.contains("apply groups directly"), "{error}");
}

#[test]
fn public_groups_are_not_callable_exports() {
    let error = diagnostic("pub conditions shared { reads {} }");
    assert!(
        error.contains("declare conditions at file scope"),
        "{error}"
    );
}

#[test]
fn bad_storage_frames_report_the_line_in_the_group_and_the_use() {
    let err = diagnostic("conditions read_missing { reads { Missing } }\n#[contract] pub fn f() apply { read_missing } {}");
    assert!(
        err.contains("line 3: unknown storage Missing")
            && err.contains("read_missing applied on line 4"),
        "{err}"
    );
}

#[test]
fn the_same_broken_result_fails_grouped_and_inline_checks() {
    let grouped = proof_error(
        "conditions next(x:u32) { ensures { result == x + 1 } }\n#[contract] pub fn f(n:u32)->u32 apply { next(n) } { n + 2 }",
    );
    let inline =
        proof_error("#[contract] pub fn f(n:u32)->u32 ensures { result == n + 1 } { n + 2 }");
    assert!(
        grouped.contains("next(n) applied on line 4") && grouped.contains("ensures"),
        "{grouped}"
    );
    assert!(inline.contains("ensures"), "{inline}");
    assert_eq!(
        grouped.split_once("Counterexample").unwrap().1,
        inline.split_once("Counterexample").unwrap().1
    );
}

#[test]
fn an_entry_auth_requirement_is_not_a_body_authorization() {
    let err = proof_error(
        "conditions approved(user: Address) { requires_auth { user } modifies {} }
        #[contract] pub fn inspect(admin:Address) apply { approved(admin) } { }",
    );
    assert!(
        err.contains("approved(admin)") && err.contains("requires_auth"),
        "{err}"
    );
}

#[test]
fn an_effect_group_does_not_reset_call_response_numbering() {
    let body = r#"
    #[contractclient]
    trait Oracle { fn quote(x:u32) -> u32; }
    conditions ask(target:Address,x:u32) { calls { Oracle::quote(target,x) } }
    #[contract] pub fn latest(a:Address,x:u32) -> u32
        apply { ask(a,x) }
        apply { ask(a,5) }
        ensures { result == response(1) }
    {
        Oracle::quote(a,x);
        Oracle::quote(a,5)
    }"#;
    model(body);
}
