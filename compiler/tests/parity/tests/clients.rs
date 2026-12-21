use super::{cross::target, Pair};
use soroban_sdk::{testutils::Address as _, Address, Env, IntoVal, Symbol, Val, Vec};

fn values(e: &Env, address: &Address) -> (Option<u32>, Option<u32>, Option<u32>) {
    e.invoke_contract(address, &Symbol::new(e, "values"), Vec::new(e))
}

#[test]
fn a_normal_generated_client_observes_the_inner_success_value() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("plain", (&a, true), 15u32);
    assert_eq!(values(p.env(), &a), (Some(11), Some(13), Some(15)));
}

#[test]
fn a_normal_generated_client_propagates_the_error_and_rolls_back_the_write() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.rejects("plain", (&a, false));
    assert_eq!(values(p.env(), &a), (None, None, None));
}

#[test]
fn a_successful_try_call_delivers_the_nested_payload() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("classify", (&a, true), 15u32);
    assert_eq!(values(p.env(), &a), (Some(11), Some(13), Some(15)));
}

#[test]
fn a_known_error_returns_the_matching_variant_and_rolls_back_changes() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("classify", (&a, false), 22u32);
    assert_eq!(values(p.env(), &a), (None, None, None));
}

#[test]
fn an_unknown_contract_error_preserves_its_original_code() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("unknown", (&a,), 4u32);
    assert_eq!(values(p.env(), &a), (None, None, None));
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
    assert_eq!(values(p.env(), &a), (Some(11), Some(13), Some(15)));
}

#[test]
fn an_untyped_client_error_stays_in_the_invocation_error_channel() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    p.returns("convert", (&a, false), 33u32);
    assert_eq!(values(p.env(), &a), (None, None, None));
}

#[test]
fn typed_dynamic_calls_also_distinguish_named_errors() {
    let p = Pair::new("clients");
    let a = target(&p, "state");
    let args: Vec<Val> = (false,).into_val(p.env());
    p.returns("dynamic", (&a, Symbol::new(p.env(), "attempt"), args), true);
    assert_eq!(values(p.env(), &a), (None, None, None));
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
