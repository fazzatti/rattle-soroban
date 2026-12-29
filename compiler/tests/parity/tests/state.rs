use crate::Pair;
use soroban_sdk::{symbol_short, Error, Symbol};

#[test]
fn the_default_wasm_guest_and_the_injected_env_share_writes_and_rollback() {
    let p = Pair::new("state");
    p.returns("ambient_read", (), 0u32);
    p.returns(
        "ambient",
        (7u32,),
        (7u32, 8u32, p.env().ledger().sequence()),
    );
    p.returns("values", (), (Some(8u32), None::<u32>, None::<u32>));
    p.rejects("ambient", (u32::MAX,));
    p.returns("ambient_read", (), 8u32);
    p.returns("clear", (), ());
    p.returns("ambient_read", (), 0u32);
}

#[test]
fn a_missing_key_stays_absent_in_all_three_domains() {
    let p = Pair::new("state");
    p.returns("present", (), (false, false, false));
    p.returns("values", (), (None::<u32>, None::<u32>, None::<u32>));
}

#[test]
fn setting_one_symbol_in_each_domain_persists_three_distinct_values() {
    let p = Pair::new("state");
    p.returns("store", (4u32,), ());
    p.returns("present", (), (true, true, true));
    p.returns("values", (), (Some(4u32), Some(5u32), Some(6u32)));
}

#[test]
fn removal_is_idempotent_even_after_a_successful_write() {
    let p = Pair::new("state");
    p.returns("store", (8u32,), ());
    p.returns("clear", (), ());
    p.returns("clear", (), ());
    p.returns("present", (), (false, false, false));
}

#[test]
fn update_uses_the_preceding_value_on_each_call() {
    let p = Pair::new("state");
    p.returns("bump", (), (1u32, 2u32, 3u32));
    p.returns("bump", (), (2u32, 4u32, 6u32));
}

#[test]
fn storage_callbacks_read_the_preceding_value_and_share_one_counter() {
    let p = Pair::new("state");
    p.returns("advance", (2u32,), (1u32, 3u32, 4u32, 2u32));
    p.returns("advance", (3u32,), (2u32, 7u32, 9u32, 2u32));
    p.returns("values", (), (Some(2u32), Some(7u32), Some(9u32)));
}

#[test]
fn a_trap_in_the_last_bound_update_rolls_back_both_earlier_writes() {
    let p = Pair::new("state");
    p.rejects("advance", (u32::MAX - 1,));
    p.returns("values", (), (None::<u32>, None::<u32>, None::<u32>));
}

#[test]
fn a_handled_update_error_keeps_the_callbacks_other_write() {
    let p = Pair::new("state");
    p.returns("guarded", (false,), (true, false, 1u32));
    p.returns("values", (), (Some(1u32), Some(7u32), None::<u32>));
    p.returns("guarded", (true,), (false, true, 1u32));
    p.returns("values", (), (Some(1u32), Some(7u32), Some(4u32)));
    p.returns("guarded", (false,), (false, false, 1u32));
    p.returns("values", (), (Some(5u32), Some(7u32), Some(4u32)));
    p.returns("guarded", (true,), (false, true, 1u32));
    p.returns("values", (), (Some(5u32), Some(7u32), Some(8u32)));
}

#[test]
fn updating_a_stored_void_preserves_presence_across_the_function_call() {
    let p = Pair::new("state");
    p.returns("marker", (false,), (7u32, 7u32));
    p.returns("marker", (true,), ((), ()));
    p.returns("marker", (false,), (7u32, 7u32));
}

#[test]
fn updating_an_optional_val_separates_a_missing_key_from_a_stored_void() {
    let p = Pair::new("state");
    // A missing key gives the callback None, so it returns Some(Void).
    // A stored Void gives it Some(None). Both serialize back to Void.
    p.returns("flagged", (0u32,), (true, true, true, true));
    p.returns("flagged", (1u32,), (false, true, true, true));
    p.returns("flagged", (2u32,), (true, true, false, false));
    p.returns("flagged", (u32::MAX,), (true, true, false, false));
}

#[test]
fn a_tuple_of_rust_literals_aliases_the_corresponding_sdk_objects() {
    let p = Pair::new("state");
    p.returns("composite", (false,), (false, 0u32, 2u32));
    p.returns("composite", (true,), (true, 1u32, 2u32));
    p.returns("composite", (false,), (false, 1u32, 2u32));
    p.returns("composite", (true,), (true, 2u32, 2u32));
    p.returns("present", (), (false, false, false));
}

#[test]
fn successful_try_update_returns_the_committed_value() {
    let p = Pair::new("state");
    p.returns("attempt", (true,), 15u32);
    p.returns("values", (), (Some(11u32), Some(13u32), Some(15u32)));
}

#[test]
fn an_error_in_the_last_domain_rolls_back_both_earlier_writes() {
    let p = Pair::new("state");
    p.returns("store", (42u32,), ());
    assert_eq!(
        p.compare("attempt", (false,)),
        Err(Error::from_contract_error(4))
    );
    p.returns("values", (), (Some(42u32), Some(43u32), Some(44u32)));
}

#[test]
fn overflow_after_the_first_write_leaves_no_partial_state() {
    let p = Pair::new("state");
    p.rejects("store", (u32::MAX,));
    p.returns("present", (), (false, false, false));
}

#[test]
fn expiration_thresholds_apply_to_the_same_ledger_entries() {
    let p = Pair::new("state");
    p.returns("store", (0u32,), ());
    p.returns("keep", (), ());
    p.returns("bounded", (), ());
    p.returns("max_ttl", (), p.env().storage().max_ttl());
}

#[test]
fn a_runtime_symbol_can_alias_the_constant_key() {
    let p = Pair::new("state");
    p.returns("alias", (symbol_short!("SCORE"), 79u32), Some(79u32));
}

#[test]
fn long_and_short_symbols_stay_distinct() {
    let p = Pair::new("state");
    p.returns("store", (55u32,), ());
    p.returns(
        "alias",
        (Symbol::new(p.env(), "ANOTHER_SCORE"), 97u32),
        Some(56u32),
    );
}

#[test]
fn if_let_uses_the_fallback_when_the_key_is_missing() {
    let p = Pair::new("state");
    p.returns("cached", (55u32,), 55u32);
}

#[test]
fn if_let_binds_a_stored_score_without_reading_the_key_twice() {
    let p = Pair::new("state");
    p.returns("store", (9u32,), ());
    p.returns("cached", (55u32,), 10u32);
}
