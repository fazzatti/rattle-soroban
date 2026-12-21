use super::{cross::target, Pair};
use soroban_sdk::{Symbol, Val, Vec};

#[test]
fn a_three_contract_call_authorizes_only_the_declared_subinvocation() {
    let p = Pair::new("nested");
    let bridge = target(&p, "cross");
    let store = target(&p, "access");
    p.returns("run", (&bridge, &store, 91u32, 91u32), ());
    let actual: Option<u32> = p.env().invoke_contract(
        &store,
        &Symbol::new(p.env(), "read"),
        Vec::<Val>::new(p.env()),
    );
    assert_eq!(actual, Some(91u32));
}

#[test]
fn changing_the_amount_after_authorization_cannot_write() {
    let p = Pair::new("nested");
    let bridge = target(&p, "cross");
    let store = target(&p, "access");
    p.rejects("run", (&bridge, &store, 91u32, 92u32));
    let actual: Option<u32> = p.env().invoke_contract(
        &store,
        &Symbol::new(p.env(), "read"),
        Vec::<Val>::new(p.env()),
    );
    assert_eq!(actual, None);
}
