//! Test explanations through the same versioned request used by VS Code.
mod support;
use serde_json::{json, Value};
use support::*;

fn hints(source: &str) -> Value {
    let mut server = ready();
    open(&mut server, source);
    request(
        &mut server,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    )["hints"]
        .take()
}

#[test]
fn the_seven_increment_hints_preserve_permissions_defaults_and_entry_state() {
    let counter = include_str!("../../../examples/verified-counter/counter.rt");
    let header = counter
        .lines()
        .position(|l| l.contains("pub fn increment"))
        .unwrap();
    let items = hints(counter);
    let first = items
        .as_array()
        .unwrap()
        .iter()
        .position(|h| h["start"] == header + 1)
        .unwrap();
    assert_eq!(
        items[first]["text"],
        "May read only COUNT from instance storage"
    );
    assert_eq!(
        items[first + 1]["text"],
        "May change only COUNT in instance storage"
    );
    assert_eq!(
        items[first + 2]["text"],
        "COUNT (0 if absent) must be less than u32::MAX"
    );
    assert_eq!(
        items[first + 3]["text"],
        "Must fail if COUNT holds u32::MAX"
    );
    assert_eq!(
        items[first + 4]["text"],
        "Must return the previous value at COUNT (0 if absent) + 1"
    );
    assert_eq!(
        items[first + 5]["text"],
        "Must return more than the previous value at COUNT (0 if absent)"
    );
    assert_eq!(
        items[first + 6]["text"],
        "COUNT must hold the returned value"
    );
    assert_eq!(items[first + 6]["end"], header + 7);
}

#[test]
fn restricted_counter_describes_the_signer_and_event_payload() {
    let counter = include_str!("../../../examples/verified-counter/counter.rt");
    let items = hints(counter);
    let first = items.as_array().unwrap().len() - 8;
    assert_eq!(
        items[first]["text"],
        "Must request authorization from OWNER in instance storage"
    );
    assert_eq!(
        items[first + 1]["text"],
        "May read only OWNER and GUARDED from instance storage"
    );
    assert_eq!(
        items[first + 3]["text"],
        "Must emit Increment with the returned value"
    );
    assert_eq!(
        items[first + 4]["text"],
        "OWNER must be present and GUARDED (0 if absent) must be less than u32::MAX"
    );
}

#[test]
fn an_exclusive_and_an_inclusive_bound_are_distinguished() {
    let items = hints("fn check(x: u32)\n    requires { x > 3 && x <= 7 }\n{}");
    assert_eq!(
        items,
        json!([{"header":[0,0],"start":1,"end":1,"text":"x must be greater than 3 and at most 7"}])
    );
}

#[test]
fn unicode_comparisons_are_normalized_in_a_multiline_condition() {
    let items = hints("fn f(x: u32)\n requires {\n  x ≥ 3 &&\n  x < 7\n }\n{}");
    assert_eq!(
        items,
        json!([{"header":[0,0],"start":1,"end":4,"text":"x must be at least 3 and less than 7"}])
    );
}

#[test]
fn a_range_with_two_different_operands_retains_both_names() {
    let items = hints("fn f(a:u32, b:u32)\n requires { a > 3 && b != 7 }\n{}");
    assert_eq!(
        items[0]["text"],
        "a must be greater than 3 and b must be different from 7"
    );
}

#[test]
fn an_empty_frame_forbids_storage_access_of_the_specified_kind() {
    let items = hints("fn f()\nreads {}\nmodifies {}\nuses {}\n{}");
    assert_eq!(items[0]["text"], "No storage reads allowed");
    assert_eq!(items[1]["text"], "No storage changes allowed");
    assert_eq!(items[2]["text"], "No restricted host calls allowed");
}

#[test]
fn mixed_durability_frames_keep_the_keys_distinct() {
    let items = hints("fn f()\n modifies { persistent[KEY], temporary[KEY] }\n{}");
    assert_eq!(
        items[0]["text"],
        "May change only KEY in persistent and KEY in temporary"
    );
}

#[test]
fn long_frames_are_described_without_dropping_a_permission() {
    let items = hints("fn f()\n reads { instance[KEY], persistent[A], temporary[B] }\n{}");
    assert_eq!(items[0]["text"], "May read only the listed storage entries");
}

#[test]
fn shorthand_frames_retain_the_key_and_index() {
    let items = hints("fn f()\n reads { Votes }\n modifies { Balances[owner] }\n{}");
    assert_eq!(items[0]["text"], "May read only from Votes");
    assert_eq!(items[1]["text"], "May change only Balances[owner]");
}

#[test]
fn a_lifetime_extension_is_only_a_permission() {
    let items =
        hints("fn f()\n modifies { env.storage().persistent().extend_ttl(&key, 100, 300) }\n{}");
    assert_eq!(
        items[0]["text"],
        "May only extend this entry’s lifetime with these arguments"
    );
}

#[test]
fn a_trap_condition_does_not_claim_a_specific_error() {
    let items = hints("fn f()\n traps_if { (temporary[KEY].is_none()) }\n{}");
    assert_eq!(items[0]["text"], "Must fail if temporary[KEY] is absent");
}

#[test]
fn a_boolean_guard_remains_part_of_an_event_explanation() {
    let items = hints("fn f()\n emits { if enabled { Paid(owner, x) } }\n{}");
    assert_eq!(
        items[0]["text"],
        "Must emit Paid(owner, x) if enabled is true"
    );
}

#[test]
fn an_authorization_with_explicit_arguments_keeps_the_payload() {
    let items = hints("fn f()\n requires_auth { owner.require_auth_for_args(args) }\n{}");
    assert_eq!(
        items[0]["text"],
        "Must request authorization from owner for args"
    );
}

#[test]
fn call_hints_keep_arguments_and_authorization_hints_name_the_principal() {
    let items =
        hints("fn f()\n requires_auth { signer }\n calls { token::balance(asset, owner) }\n{}");
    assert_eq!(items[0]["text"], "Must request authorization from signer");
    assert_eq!(items[1]["text"], "Must call token::balance(asset, owner)");
}

#[test]
fn host_permissions_are_distinct_from_required_validation_and_authorization() {
    let items = hints("fn f()\n uses { log_from_linear_memory }\n validates { check(a) }\n authorizes { permit(b) }\n{}");
    assert_eq!(items[0]["text"], "May use only log_from_linear_memory");
    assert_eq!(items[1]["text"], "Must check the signature with check(a)");
    assert_eq!(items[2]["text"], "Must authorize with permit(b)");
}

#[test]
fn ordered_categories_keep_their_trace_semantics() {
    let items = hints("fn f()\nemits { A(), B() }\ncalls { f(), g() }\nrequires_auth { owner, donor }\nvalidates { f(), g() }\nauthorizes { f(), g() }\n{}");
    assert_eq!(items[0]["text"], "Requires the listed events in order");
    assert_eq!(
        items[1]["text"],
        "Requires the listed external calls in order"
    );
    assert_eq!(
        items[2]["text"],
        "Requires the listed authorization requests in order"
    );
    assert_eq!(
        items[3]["text"],
        "Requires the listed signature checks in order"
    );
    assert_eq!(
        items[4]["text"],
        "Requires the listed nested authorizations in order"
    );
}

#[test]
fn arithmetic_parentheses_and_negative_limits_are_preserved() {
    let items = hints("fn f()\n requires { x >= -3 }\n ensures { result == (x + 1) * 2 - 1 }\n ensures { result >= x }\n{}");
    assert_eq!(items[0]["text"], "x must be at least -3");
    assert_eq!(items[1]["text"], "Must return (x + 1) × 2 - 1");
    assert_eq!(items[2]["text"], "The result must be at least x");
}

#[test]
fn a_completed_rule_before_an_incomplete_edit_still_has_help() {
    let items = hints("fn f()\n reads { instance[A] }\n requires { x > }\n ensures {");
    assert_eq!(items.as_array().unwrap().len(), 1);
}

#[test]
fn comments_and_string_contents_cannot_supply_a_fake_hint() {
    let items = hints("fn f()\n // reads { instance[COUNT] }\n { let a = \"ensures { true }\"; }");
    assert_eq!(items, json!([]));
}

#[test]
fn unsupported_expressions_do_not_get_a_guess() {
    let items = hints("fn f()\nrequires { x > 3 || x <= 7 }\nensures { result == x / y }\nreads { if ok { Owner } }\ntraps_if { !ok }\nuses { a, b }\n{}");
    assert_eq!(items, json!([]));
}

#[test]
fn incomplete_or_invalid_effects_are_handled_without_false_descriptions() {
    let items = hints("fn f()\nemits { if ok {} }\ncalls { if ok { a() } else { b() } }\nrequires_auth { 33 }\nuses { for i in 0..n { action() } }\nrequires { 1, 2 }\n{}");
    assert_eq!(items, json!([]));
}

#[test]
fn inline_explanations_do_not_land_after_a_method_body() {
    let items = hints("fn f()\n requires { x > 3 } { x }");
    assert_eq!(items, json!([]));
}

#[test]
fn keyword_hover_provides_the_explanation_and_the_proof_scope() {
    let msg = cursor(
        &mut ready(),
        "fn check(x:u32)\n re|quires { x > 3 && x <= 7 }\n{}",
        "textDocument/hover",
    );
    let text = msg["contents"]["value"].as_str().unwrap();
    assert!(
        text.contains("x must be greater than 3 and at most 7"),
        "{text}"
    );
    assert!(text.contains("does not add a runtime guard"), "{text}");
}

#[test]
fn a_cloned_authorization_argument_stays_visible() {
    let items = hints("fn f()\n requires_auth { owner.clone() }\n{}");
    assert_eq!(
        items[0]["text"],
        "Must request authorization from owner.clone()"
    );
}

#[test]
fn both_rules_belong_to_the_entire_multiline_function_signature() {
    let items = hints(
        "#[contract]\npub\nfn choose(\n    amount: u32,\n) ->\n    u32\n    requires { amount > 0 }\n    ensures { result == amount }\n{ amount }",
    );
    assert_eq!(items[0]["header"], json!([1, 5]));
    assert_eq!(items[1]["header"], json!([1, 5]));
    assert_eq!(items[0]["start"], 6);
    assert_eq!(items[1]["end"], 7);
}

#[test]
fn every_parameter_line_of_a_group_selects_its_own_rules() {
    let items = hints(
        "conditions bounded(\r\n    x: u32,\r\n    max: u32\r\n)\r\n{\r\n    requires { x <= max }\r\n    ensures { result == x }\r\n}\r\nfn pick(x:u32)\r\n    apply { bounded(x, 3) }\r\n{ x }",
    );
    assert_eq!(items[0]["header"], json!([0, 4]));
    assert_eq!(items[1]["header"], json!([0, 4]));
    assert_eq!(items[2]["header"], json!([8, 8]));
    assert_eq!(items[2]["text"], "Applies 2 conditions with x = x, max = 3");
}

#[test]
fn an_unfinished_last_rule_keeps_the_complete_rules_attached_to_the_header() {
    let items = hints("fn read() -> u32\n    reads {}\n    modifies {}\n    ensures { res");
    assert_eq!(items.as_array().unwrap().len(), 2);
    assert_eq!(items[0]["header"], json!([0, 0]));
    assert_eq!(items[1]["header"], json!([0, 0]));
}

#[test]
fn the_group_header_skips_an_unsupported_rule_without_hiding_the_next_explanation() {
    let items = hints(
        "conditions example(x:u32) {\n    requires { x > 0 || x == 0 }\n    ensures { result == x }\n}",
    );
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["header"], json!([0, 0]));
    assert_eq!(items[0]["start"], 2);
    assert_eq!(items[0]["text"], "Must return x");
}

#[test]
fn checked_disjunctions_keep_the_entry_condition_distinct_from_the_return_rule() {
    let source = "#![dialect(Rust)] #![soroban]\n#[contract] pub fn f(x:u32) -> u32\n requires { x == 0 || (x > 3 && x <= 7) }\n ensures { x == 0 || result == x }\n{ x }";
    let items = hints(source);
    assert_eq!(
        items[0]["text"],
        "x must be greater than 3 and at most 7 unless x is equal to 0"
    );
    assert_eq!(items[1]["text"], "Must return x unless x is equal to 0");
}

#[test]
fn the_collectible_range_rejects_either_invalid_amount() {
    let source = include_str!("../../../examples/collectible/collectible.rt");
    let line = source
        .lines()
        .position(|l| l.contains("traps_if { amount == 0 || amount > 8 }"))
        .unwrap();
    let items = hints(source);
    let rule = items
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["start"] == line)
        .unwrap();
    assert_eq!(
        rule["text"],
        "Must fail if amount is equal to 0 or amount is greater than 8"
    );
}

#[test]
fn a_missing_invoice_is_a_failure_condition() {
    let source = include_str!("../../../examples/invoice/invoice.rt");
    let line = source
        .lines()
        .position(|l| l.contains("traps_if { !Invoices.has(id) }"))
        .unwrap();
    let items = hints(source);
    let rule = items
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["start"] == line)
        .unwrap();
    assert_eq!(rule["text"], "Must fail if Invoices[id] is absent");
}

#[test]
fn a_large_complete_postcondition_gets_its_scope_without_reparsing_the_expression() {
    let expr = vec!["result == x"; 38].join(" && ");
    let items = hints(&format!("#![dialect(Rust)] #![soroban]\n#[contract] pub fn f(x:u32) -> u32\n ensures {{ {expr} }}\n{{ x }}"));
    assert_eq!(
        items[0]["text"],
        "Must hold on every successful return in the proof domain"
    );
}

#[test]
fn a_long_group_binding_does_not_leave_a_truncated_argument() {
    let source = "#![dialect(Rust)] #![soroban]
conditions check(original_amount:u32, minimum_value:u32, maximum_value:u32) { requires { original_amount > minimum_value && original_amount <= maximum_value } }
#[contract] pub fn f(current_amount:u32, minimum_accepted:u32, maximum_accepted:u32) -> u32
 apply { check(current_amount, minimum_accepted, maximum_accepted) }
{ current_amount }";
    assert_eq!(open(&mut ready(), source)["diagnostics"], json!([]));
    let items = hints(source);
    assert_eq!(
        items[0]["text"],
        "Applies the named group of conditions here"
    );
}

#[test]
fn hovering_a_partial_rule_still_explains_the_keyword_without_a_verdict() {
    let msg = cursor(
        &mut ready(),
        "fn f(x:u32)\n ens|ures { result >",
        "textDocument/hover",
    );
    let help = msg["contents"]["value"].as_str().unwrap();
    assert!(help.contains("Postcondition."), "{help}");
    assert!(!help.contains("Must return"), "{help}");
}

#[test]
fn a_compound_precondition_explains_the_choices_on_entry() {
    let source = "#![dialect(Rust)] #![soroban]\n#[contract] pub fn f(x:u32, paused:bool) -> u32\n requires { x == 0 || !paused }\n{ x }";
    let items = hints(source);
    assert_eq!(
        items[0]["text"],
        "At least one of these alternatives must hold on entry"
    );
}
