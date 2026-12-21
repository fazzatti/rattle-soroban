use super::{artifacts, Pair};
use soroban_sdk::{testutils::Address as _, Address, IntoVal, Symbol, Val, Vec};

pub(super) fn target(p: &Pair, name: &str) -> Address {
    let code = std::fs::read(artifacts().join(format!("rust/reference_{name}.wasm"))).unwrap();
    let a = p.env().register(code.as_slice(), ());
    let b = p.rattle.env.register(code.as_slice(), ());
    assert_eq!(a, b);
    a
}

#[test]
fn dynamic_invocation_keeps_the_callees_signed_result() {
    let p = Pair::new("cross");
    let target = target(&p, "arithmetic");
    let args: Vec<Val> = (-7i64, 3i64).into_val(p.env());
    p.returns(
        "relay",
        (target, Symbol::new(p.env(), "remainder"), args),
        -1i64,
    );
}

#[test]
fn typed_call_converts_the_return_value() {
    let p = Pair::new("cross");
    let target = target(&p, "arithmetic");
    let args: Vec<Val> = (u64::MAX,).into_val(p.env());
    p.returns(
        "typed",
        (target, Symbol::new(p.env(), "low"), args),
        u32::MAX,
    );
}

#[test]
fn typed_call_rejects_a_valid_response_of_the_wrong_type() {
    let p = Pair::new("cross");
    let target = target(&p, "arithmetic");
    let args: Vec<Val> = (-7i64, 3i64).into_val(p.env());
    p.rejects("typed", (target, Symbol::new(p.env(), "remainder"), args));
}

#[test]
fn conversion_failure_keeps_the_outer_call_successful() {
    let p = Pair::new("cross");
    let target = target(&p, "arithmetic");
    let args: Vec<Val> = (-7i64, 3i64).into_val(p.env());
    let method = Symbol::new(p.env(), "remainder");
    p.returns("attempted", (&target, &method, &args), true);
    p.returns("classify", (&target, &method, &args), 11u32);
}

#[test]
fn valid_conversion_preserves_the_result_inside_try_call() {
    let p = Pair::new("cross");
    let target = target(&p, "arithmetic");
    let args: Vec<Val> = (8u64,).into_val(p.env());
    p.returns(
        "classify",
        (target, Symbol::new(p.env(), "low"), args),
        8u32,
    );
}

#[test]
fn trapped_subcall_is_an_invocation_error() {
    let p = Pair::new("cross");
    let target = target(&p, "arithmetic");
    let args: Vec<Val> = (7i64, 0i64).into_val(p.env());
    let method = Symbol::new(p.env(), "remainder");
    p.returns("attempted", (&target, &method, &args), false);
    p.returns("classify", (&target, &method, &args), 12u32);
}

#[test]
fn missing_target_returns_an_outer_failure() {
    let p = Pair::new("cross");
    let target = Address::generate(p.env());
    p.returns(
        "attempted",
        (
            target,
            Symbol::new(p.env(), "missing"),
            Vec::<Val>::new(p.env()),
        ),
        false,
    );
}

#[test]
fn child_contract_error_rolls_back_state_and_the_caller_recovers() {
    let p = Pair::new("cross");
    let target = target(&p, "state");
    let args: Vec<Val> = (false,).into_val(p.env());
    p.returns(
        "classify",
        (&target, Symbol::new(p.env(), "attempt"), args),
        12u32,
    );
    p.returns(
        "relay",
        (
            target,
            Symbol::new(p.env(), "present"),
            Vec::<Val>::new(p.env()),
        ),
        (false, false, false),
    );
}
