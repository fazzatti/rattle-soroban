use crate::{observed, Guest};
use soroban_sdk::{
    testutils::{Events, Ledger},
    vec, Address, BytesN, Error, IntoVal, String, Symbol,
};

#[test]
fn the_protocol_host_links_all_production_functions_in_one_guest() {
    let g = Guest::new();
    assert_eq!(
        g.call::<u32>("get_ledger_version", ()),
        g.env.ledger().get().protocol_version
    );
}

#[test]
fn ledger_time_and_network_are_the_current_invocation_context() {
    let g = Guest::new();
    let e = &g.env;
    e.ledger().set_sequence_number(1234);
    e.ledger().set_timestamp(1_765_000_234);
    e.ledger().set_network_id([5; 32]);
    assert_eq!(g.call::<u32>("get_ledger_sequence", ()), 1234);
    assert_eq!(g.call::<u64>("get_ledger_timestamp", ()), 1_765_000_234);
    assert_eq!(
        g.call::<BytesN<32>>("get_ledger_network_id", ()),
        BytesN::from_array(e, &[5; 32])
    );
    assert_eq!(
        g.call::<u32>("get_max_live_until_ledger", ()),
        e.ledger().max_live_until_ledger()
    );
    assert_eq!(g.call::<Address>("get_current_contract_address", ()), g.id);
}

#[test]
fn objects_compare_by_value() {
    let g = Guest::new();
    let a = String::from_str(&g.env, "Alice");
    let b = String::from_str(&g.env, "Bob");
    assert_eq!(g.call::<i64>("obj_cmp", (a, b)), -1);
}

#[test]
fn a_guest_event_is_attributed_to_the_calling_contract() {
    let g = Guest::new();
    let topics = vec![&g.env, Symbol::new(&g.env, "balance")];
    g.call::<()>("contract_event", (topics, 52i128));
    assert_eq!(
        g.env
            .events()
            .all()
            .filter_by_contract(&g.id)
            .events()
            .len(),
        1
    );
}

#[test]
fn fail_with_error_preserves_the_contract_error_code() {
    let g = Guest::new();
    let expected = Error::from_contract_error(19);
    let result = g.env.try_invoke_contract::<(), Error>(
        &g.id,
        &g.method("fail_with_error"),
        (expected,).into_val(&g.env),
    );
    assert_eq!(result, Err(Ok(expected)));
    observed("fail_with_error");
}

#[test]
fn a_diagnostic_log_is_separate_from_contract_events() {
    let g = Guest::new();
    g.call::<()>("log_from_linear_memory", (0u32, 0u32, 0u32, 0u32));
    assert!(g.env.events().all().events().is_empty());
}
