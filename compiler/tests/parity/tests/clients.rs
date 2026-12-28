use super::{cross::target, Pair};
use soroban_sdk::{
    testutils::Address as _, xdr::ScAddress, Address, Env, IntoVal, Symbol, TryFromVal, Val, Vec,
};

fn values(p: &Pair, address: &Address) -> (Option<u32>, Option<u32>, Option<u32>) {
    // Reads between writes are invocations too. Run the same query on
    // both ledgers so their authorization histories remain comparable.
    let id = ScAddress::from(address);
    let read = |e: &Env| -> (Option<u32>, Option<u32>, Option<u32>) {
        let target = Address::try_from_val(e, &id).unwrap();
        e.invoke_contract(&target, &Symbol::new(e, "values"), Vec::new(e))
    };
    let expected = read(&p.rust.env);
    assert_eq!(read(&p.rattle.env), expected);
    expected
}

#[test]
fn extended_client_shares_the_target_across_attempts_and_state_reads() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("checkpoint", (&a, false, 41u32), (0u32, 41u32));
    assert_eq!(values(&p, &a), (None, None, None));
    p.returns("checkpoint", (&a, true, 42u32), (15u32, 13u32));
    p.returns("checkpoint", (&a, false, 43u32), (0u32, 13u32));
    assert_eq!(values(&p, &a), (Some(11), Some(13), Some(15)));
}

#[test]
fn borrowed_client_functions_keep_the_receiver_order_and_nested_status() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("qualified", (&a, false, 41u32), (22u32, 41u32, 1234u32));
    assert_eq!(values(&p, &a), (None, None, None));
    p.returns("qualified", (&a, true, 42u32), (15u32, 13u32, 1234u32));
    p.returns("qualified", (&a, false, 43u32), (22u32, 13u32, 1234u32));
    assert_eq!(values(&p, &a), (Some(11), Some(13), Some(15)));
    let missing = target(&p, "arithmetic");
    p.returns(
        "qualified",
        (&missing, true, 44u32),
        (23u32, u32::MAX, 1234u32),
    );
}

#[test]
fn a_normal_generated_client_observes_the_inner_success_value() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("plain", (&a, true), 15u32);
    assert_eq!(values(&p, &a), (Some(11), Some(13), Some(15)));
}

#[test]
fn a_normal_generated_client_propagates_the_error_and_rolls_back_the_write() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.rejects("plain", (&a, false));
    assert_eq!(values(&p, &a), (None, None, None));
}

#[test]
fn a_successful_try_call_delivers_the_nested_payload() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("classify", (&a, true), 15u32);
    assert_eq!(values(&p, &a), (Some(11), Some(13), Some(15)));
}

#[test]
fn a_known_error_returns_the_matching_variant_and_rolls_back_changes() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("classify", (&a, false), 22u32);
    assert_eq!(values(&p, &a), (None, None, None));
}

#[test]
fn an_unknown_contract_error_preserves_its_original_code() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("unknown", (&a,), 4u32);
    assert_eq!(values(&p, &a), (None, None, None));
}

#[test]
fn alias_and_literal_results_classify_the_same_foreign_code_differently() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    // Both declarations resolve to Result<u32, OldStatus>. Only the
    // explicitly spelled Result selects OldStatus as the invocation error.
    p.returns("alias_status", (&a,), true);
    p.returns("unknown", (&a,), 4u32);
    assert_eq!(values(&p, &a), (None, None, None));
}

#[test]
fn a_missing_method_is_an_abort_instead_of_a_contract_error() {
    let p = Pair::new("clients");
    let a = target(&p, "arithmetic");
    p.returns("classify", (a, false), 23u32);
}

#[test]
fn missing_addresses_use_the_abort_channel_too() {
    let p = Pair::new("clients");
    p.returns("unknown", (Address::generate(p.env()),), 41u32);
}

#[test]
fn a_successful_subcall_with_the_wrong_return_type_keeps_its_writes() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("convert", (&a, true), 32u32);
    assert_eq!(values(&p, &a), (Some(11), Some(13), Some(15)));
}

#[test]
fn an_untyped_client_error_stays_in_the_invocation_error_channel() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("convert", (&a, false), 33u32);
    assert_eq!(values(&p, &a), (None, None, None));
}

#[test]
fn typed_dynamic_calls_also_distinguish_named_errors() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    let args: Vec<Val> = (false,).into_val(p.env());
    p.returns("dynamic", (&a, Symbol::new(p.env(), "attempt"), args), true);
    assert_eq!(values(&p, &a), (None, None, None));
}

#[test]
fn a_successful_dynamic_call_does_not_match_the_nested_error_case() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    let args: Vec<Val> = (true,).into_val(p.env());
    p.returns(
        "dynamic",
        (&a, Symbol::new(p.env(), "attempt"), args),
        false,
    );
}

#[test]
fn the_scrutinee_is_never_unwrapped_when_an_outer_pattern_fails() {
    let p = Pair::new("clients");
    p.returns("nested", (None::<bool>,), 3u32);
    p.returns("nested", (Some(false),), 2u32);
    p.returns("nested", (Some(true),), 1u32);
}

#[test]
fn retargeted_client_uses_the_new_contract_and_keeps_the_old_snapshot() {
    let p = Pair::new("clients");
    let old = target(&p, "arithmetic");
    let new = target(&p, "state");
    p.returns("route", (&old, &new), (old.clone(), new.clone(), 15u32));
    p.rejects("route", (&new, &old));
    assert_eq!(values(&p, &new), (Some(11), Some(13), Some(15)));
}

#[test]
fn client_fields_retain_the_address_for_auth_and_use_the_callers_storage() {
    let p = Pair::new("clients");
    let a = Address::generate(p.env());
    p.returns("inline", (&a,), (100u32, a.clone(), 2u32));
    p.rejects("remember", (&a,));
    p.rust.env.mock_all_auths();
    p.rattle.env.mock_all_auths();
    p.returns("remember", (&a,), 100u32);
    let auth = p.env().auths();
    assert_eq!(auth.len(), 1);
    assert_eq!(auth[0].0, a);
    p.env().as_contract(&p.rust.address, || {
        assert_eq!(p.env().storage().instance().get::<_, u32>(&a), Some(100));
    });
}
