use crate::Pair;
use soroban_sdk::{symbol_short, Error, Symbol};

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
