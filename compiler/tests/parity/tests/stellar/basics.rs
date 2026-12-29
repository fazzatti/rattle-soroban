use super::{record_auth, Pair};
use soroban_sdk::{map, symbol_short, testutils::Address as _, vec, Address, Error, String};

#[test]
fn greeting_returns_the_original_string_after_the_salutation() {
    let p = Pair::new("hello_world");
    let e = p.env();
    let who = String::from_str(e, "Café 🌍");
    p.returns(
        "hello",
        (&who,),
        vec![e, String::from_str(e, "Hello"), who.clone()],
    );
}

#[test]
fn logging_has_no_return_or_ledger_effect() {
    Pair::new("logging").returns("hello", (symbol_short!("world"),), ());
}

#[test]
fn counter_persists_across_invocations() {
    let p = Pair::new("increment");
    p.returns("increment", (), 1u32);
    p.returns("increment", (), 2u32);
}

#[test]
fn each_increment_emits_the_same_topic_and_payload() {
    let p = Pair::new("events");
    p.returns("increment", (), 1u32);
    p.returns("increment", (), 2u32);
}

#[test]
fn state_records_the_last_increment_and_total() {
    let p = Pair::new("custom_types");
    let e = p.env();
    p.returns("increment", (17u32,), 17u32);
    p.returns("increment", (9u32,), 26u32);
    p.rejects("increment", (u32::MAX,));
    p.returns(
        "get_state",
        (),
        map![
            e,
            (symbol_short!("count"), 26u32),
            (symbol_short!("last_incr"), 9u32)
        ],
    );
}

#[test]
fn the_sixth_increment_returns_the_declared_contract_error() {
    let p = Pair::new("errors");
    for count in 1..=5u32 {
        p.returns("increment", (), count);
    }
    assert_eq!(
        p.compare("increment", ()),
        Err(Error::from_contract_error(1))
    );
}

#[test]
fn an_unsigned_increment_cannot_create_a_balance() {
    let p = Pair::new("auth");
    let owner = Address::generate(p.env());
    p.rejects("increment", (&owner, 100u32));
    record_auth(&p);
    p.returns("increment", (&owner, 2u32), 2u32);
}

#[test]
fn counters_are_scoped_to_the_authorizing_user() {
    let p = Pair::new("auth");
    record_auth(&p);
    let a = Address::generate(p.env());
    let b = Address::generate(p.env());
    p.returns("increment", (&a, 2u32), 2u32);
    p.returns("increment", (&b, 9u32), 9u32);
    p.returns("increment", (&a, 3u32), 5u32);
    p.rejects("increment", (&a, u32::MAX));
}

#[test]
fn allocated_sequence_uses_a_growing_vector_of_local_words() {
    let p = Pair::new("alloc");
    // Include a large vector and both sides of the first checked
    // overflow under the same ordinary host limits as every other call.
    for count in [0u32, 1, 2, 5, 17, 64, 4_096, 92_681, 92_682] {
        p.returns("sum", (count,), (0..count).sum::<u32>());
    }
    p.rejects("sum", (92_683u32,));
}
