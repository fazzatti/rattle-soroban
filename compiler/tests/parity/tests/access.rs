use super::{Guest, Pair};
use soroban_sdk::{
    testutils::{Address as _, AuthorizedFunction, MockAuth, MockAuthInvoke},
    vec, Address, IntoVal, Symbol, Val, Vec,
};

pub(super) fn allow(guest: &Guest, owner: &Address, method: &str, args: Vec<Val>) {
    guest.env.mock_auths(&[MockAuth {
        address: owner,
        invoke: &MockAuthInvoke {
            contract: &guest.address,
            fn_name: method,
            args,
            sub_invokes: &[],
        },
    }]);
}

#[test]
fn missing_authorization_prevents_storage_and_publication() {
    let p = Pair::new("access");
    let owner = Address::generate(p.env());
    p.rejects("store", (owner, 5u32));
    p.returns("read", (), None::<u32>);
}

#[test]
fn recording_checks_the_exact_contract_method_and_full_arguments() {
    let p = Pair::new("access");
    let e = p.env();
    let owner = Address::generate(e);
    e.mock_all_auths();
    p.rattle.env.mock_all_auths();
    p.returns("store", (owner.clone(), 12u32), ());
    let auth = e.auths();
    assert_eq!(auth.len(), 1);
    assert_eq!(auth[0].0, owner);
    let AuthorizedFunction::Contract((target, name, args)) = &auth[0].1.function else {
        panic!()
    };
    assert_eq!(target, &p.rust.address);
    assert_eq!(name, &Symbol::new(e, "store"));
    let full: Vec<Val> = (owner, 12u32).into_val(e);
    assert_eq!(args, &full);
    p.returns("read", (), Some(12u32));
}

#[test]
fn signing_the_wrong_amount_rejects_an_otherwise_matching_invocation() {
    let p = Pair::new("access");
    let a = Address::generate(p.env());
    let b = Address::generate(&p.rattle.env);
    allow(&p.rust, &a, "store", (a.clone(), 8u32).into_val(p.env()));
    allow(
        &p.rattle,
        &b,
        "store",
        (b.clone(), 8u32).into_val(&p.rattle.env),
    );
    p.rejects("store", (a, 9u32));
    p.returns("read", (), None::<u32>);
}

#[test]
fn a_different_principal_cannot_authorize_the_same_arguments() {
    let p = Pair::new("access");
    let owner = Address::generate(p.env());
    let _ = Address::generate(&p.rattle.env);
    let a = Address::generate(p.env());
    let b = Address::generate(&p.rattle.env);
    allow(
        &p.rust,
        &a,
        "authorize",
        vec![p.env(), 7u32.into_val(p.env())],
    );
    allow(
        &p.rattle,
        &b,
        "authorize",
        vec![&p.rattle.env, 7u32.into_val(&p.rattle.env)],
    );
    p.rejects("authorize", (owner, 7u32, Symbol::new(p.env(), "wrong")));
    p.returns("read", (), None::<u32>);
}

#[test]
fn only_the_custom_payload_is_required_for_argument_authorization() {
    let p = Pair::new("access");
    let a = Address::generate(p.env());
    let b = Address::generate(&p.rattle.env);
    allow(
        &p.rust,
        &a,
        "authorize",
        vec![p.env(), 7u32.into_val(p.env())],
    );
    allow(
        &p.rattle,
        &b,
        "authorize",
        vec![&p.rattle.env, 7u32.into_val(&p.rattle.env)],
    );
    p.returns("authorize", (a, 7u32, Symbol::new(p.env(), "ok")), ());
    p.returns("read", (), Some(7u32));
}

#[test]
fn late_abort_rolls_back_a_write_and_marks_the_failed_event() {
    let p = Pair::new("access");
    let a = Address::generate(p.env());
    p.rust.env.mock_all_auths();
    p.rattle.env.mock_all_auths();
    p.returns("cancel", (a.clone(), 8u32, false), ());
    p.rejects("cancel", (a, 9u32, true));
    let snapshot = p.rust.state();
    assert!(snapshot.events.0.iter().any(|event| event.failed_call));
    p.returns("read", (), Some(8u32));
}

#[test]
fn a_bound_tuple_authorizes_only_the_supplied_amounts_in_order() {
    let p = Pair::new("access");
    let a = Address::generate(p.env());
    let b = Address::generate(&p.rattle.env);
    allow(
        &p.rust,
        &a,
        "sign_pair",
        (i128::MAX, -9i128).into_val(p.env()),
    );
    allow(
        &p.rattle,
        &b,
        "sign_pair",
        (i128::MAX, -9i128).into_val(&p.rattle.env),
    );
    p.returns("sign_pair", (a, i128::MAX, -9i128), ());
}

#[test]
fn a_signature_for_the_reversed_tuple_is_insufficient() {
    let p = Pair::new("access");
    let a = Address::generate(p.env());
    let b = Address::generate(&p.rattle.env);
    allow(
        &p.rust,
        &a,
        "sign_pair",
        (-9i128, i128::MAX).into_val(p.env()),
    );
    allow(
        &p.rattle,
        &b,
        "sign_pair",
        (-9i128, i128::MAX).into_val(&p.rattle.env),
    );
    p.rejects("sign_pair", (a, i128::MAX, -9i128));
}
