use crate::Guest;
use soroban_sdk::{
    testutils::{Address as _, AuthorizedFunction, MuxedAddress as _},
    vec, Address, MuxedAddress, String, Symbol, Val, Vec,
};

#[test]
fn stellar_strkeys_preserve_plain_and_muxed_destinations() {
    let g = Guest::new();
    let a = Address::generate(&g.env);
    let text = g.call::<String>("address_to_strkey", (&a,));
    assert_eq!(text, a.to_string());
    assert_eq!(g.call::<Address>("strkey_to_address", (text,)), a);
    let to = MuxedAddress::new(&a, u64::MAX);
    let routed = g.call::<String>("muxed_address_to_strkey", (&to,));
    assert_eq!(routed, to.to_strkey());
    let roundtrip = g.call::<MuxedAddress>("strkey_to_muxed_address", (routed,));
    assert_eq!(
        g.call::<Address>("get_address_from_muxed_address", (&roundtrip,)),
        a
    );
    assert_eq!(
        g.call::<u64>("get_id_from_muxed_address", (&roundtrip,)),
        u64::MAX
    );
}

#[test]
fn the_host_can_distinguish_a_deployed_contract_from_an_unregistered_address() {
    let g = Guest::new();
    let unknown = Address::generate(&g.env);
    assert!(g
        .call::<Option<Val>>("get_address_executable", (&unknown,))
        .is_none());
    assert!(g
        .call::<Option<Val>>("get_address_executable", (&g.id,))
        .is_some());
}

#[test]
fn auth_for_args_uses_the_supplied_payload() {
    let g = Guest::new();
    g.env.mock_all_auths();
    let a = Address::generate(&g.env);
    g.call::<()>("require_auth", (&a,));
    assert_eq!(g.env.auths()[0].0, a);
    let payload = vec![&g.env, Symbol::new(&g.env, "one")];
    g.call::<()>("require_auth_for_args", (&a, &payload));
    let (signer, auth) = &g.env.auths()[0];
    assert_eq!(signer, &a);
    let AuthorizedFunction::Contract((_, method, args)) = &auth.function else {
        panic!()
    };
    assert_eq!(method, &g.method("require_auth_for_args"));
    assert_eq!(args.len(), 1);
    g.call::<()>("authorize_as_curr_contract", (Vec::<Val>::new(&g.env),));
}
