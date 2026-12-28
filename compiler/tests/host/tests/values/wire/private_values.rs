//! Count the conversions in ledger state, including the first rejected
//! field. Compare both guests with the same independent expectations.
use soroban_sdk::{
    contract, contractclient, contractimpl,
    testutils::EnvTestConfig,
    xdr::{ScErrorCode, ToXdr},
    Address, Env, Error, IntoVal, Symbol, Val,
};

#[contract]
struct Responder;

#[contractimpl]
impl Responder {
    pub fn mix(first: u32, later: u32) -> u32 {
        first + later
    }
    pub fn maybe_digit(v: Option<u32>) -> Option<u32> {
        v
    }
    pub fn small() -> u32 {
        7
    }
    pub fn large() -> u32 {
        42
    }
    pub fn other() -> bool {
        false
    }
    pub fn reject() -> Result<u32, Error> {
        Err(Error::from_contract_error(73))
    }
}

#[allow(dead_code)]
#[contractclient(name = "PrivateClient")]
trait PrivateInputs {
    fn validate_word(e: Env, raw: Val, grouped: bool) -> u32;
    fn maybe(e: Env, raw: Val) -> u32;
    fn opt_word(e: Env, n: u32) -> Val;
    fn read_pair(e: Env, raw: Val) -> u32;
    fn save_pair(e: Env, a: u32, b: u32) -> bool;
    fn read_words(e: Env, raw: Val) -> u32;
    fn words(e: Env, a: u32, b: u32) -> bool;
    fn tagged(e: Env, raw: Val) -> u32;
    fn wrap(e: Env, n: u32) -> u32;
    fn stored(e: Env, raw: Val) -> u32;
    fn serialized(e: Env, n: u32) -> u32;
    fn order(e: Env) -> bool;
    fn eager(e: Env) -> u32;
    fn generated(e: Env, to: Address, mode: u32) -> u32;
    fn caller(e: Env, to: Address, method: Symbol, mode: u32) -> u32;
}

#[test]
fn aggregate_conversions_and_nested_call_channels_match_the_sdk() {
    let bad = ScErrorCode::UnexpectedType as u32;
    let invalid = ScErrorCode::InvalidInput as u32;
    for (compiler, wasm) in super::independent_guests(
        include_str!("private_inputs.rs"),
        "RATTLE_PRIVATE_INPUTS_WASM",
    ) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let id = e.register(wasm.as_slice(), ());
        let responder = e.register(Responder, ());
        let client = PrivateClient::new(&e, &id);
        let mut previous = 0;
        let mut used = |n, op: &str| {
            let now = e.as_contract(&id, || {
                e.storage().instance().get::<_, u32>(&1u32).unwrap_or(0)
            });
            assert_eq!(now - previous, n, "{compiler} {op}");
            previous = now;
        };
        let seven: Val = 7u32.into_val(&e);
        let big: Val = 13u32.into_val(&e);
        let wrong: Val = false.into_val(&e);
        let missing = Val::VOID.to_val();
        let exceeded = ScErrorCode::ExceededLimit as u32;
        for (raw, expected) in [
            (seven, 7),
            (big, 113),
            (wrong, 200 + invalid),
            (98u32.into_val(&e), 300 + exceeded),
            (99u32.into_val(&e), 300 + exceeded),
        ] {
            for grouped in [false, true] {
                assert_eq!(
                    client.validate_word(&raw, &grouped),
                    expected,
                    "{compiler} grouped={grouped}"
                );
                used(1, "codec error and error propagation");
            }
        }
        for (raw, expected, count) in [
            (seven, 7, 1),
            (missing, 10, 0),
            (big, 11, 1),
            (wrong, 11, 1),
        ] {
            assert_eq!(client.maybe(&raw), expected, "{compiler} maybe");
            used(count, "maybe");
        }
        for (input, word, count) in [(7u32, seven, 1), (100, missing, 0), (13, wrong, 1)] {
            assert_eq!(client.opt_word(&input).to_xdr(&e), word.to_xdr(&e));
            used(count, "opt_word");
        }
        for (a, b, yes, count) in [(1u32, 9u32, true, 2), (10, 8, false, 1), (1, 10, false, 2)] {
            assert_eq!(client.save_pair(&a, &b), yes);
            used(count, "save_pair");
            assert_eq!(client.words(&a, &b), yes);
            used(count, "words");
            let saved = e.as_contract(&id, || e.storage().instance().get::<_, Val>(&2u32).unwrap());
            assert_eq!(saved.to_xdr(&e), (1u32, 9u32).to_xdr(&e));
        }
        for (raw, expected, count) in [
            ((seven, seven).into_val(&e), 77, 2),
            ((wrong, seven).into_val(&e), 100 + bad, 1),
            ((big, seven).into_val(&e), 100 + bad, 1),
            ((seven, big).into_val(&e), 100 + bad, 2),
            (wrong, 100 + bad, 0),
        ] {
            assert_eq!(client.read_pair(&raw), expected);
            used(count, "read_pair");
        }
        let short: Val = (seven,).into_val(&e);
        assert!(client.try_read_pair(&short).is_err());
        used(0, "wrong arity");
        assert_eq!(client.read_words(&seven), 79);
        used(2, "read_words");
        assert_eq!(client.read_words(&wrong), 100 + bad);
        used(1, "read_words failure");
        for (raw, expected, count) in [
            (seven, 7, 1),
            (big, 100, 1),
            (Error::from_contract_error(42).to_val(), 42, 0),
        ] {
            assert_eq!(client.tagged(&raw), expected);
            used(count, "tagged");
        }
        for (n, expected, count) in [(7u32, 7, 1), (13, 100, 1), (100, 42, 0)] {
            assert_eq!(client.wrap(&n), expected);
            used(count, "wrap");
        }
        assert_eq!(client.stored(&missing), 10);
        used(0, "stored None");
        assert_eq!(client.stored(&seven), 7);
        used(1, "stored Some");
        assert!(client.try_stored(&wrong).is_err());
        used(0, "rollback bad storage decode");
        assert_eq!(client.serialized(&7), 7);
        used(2, "to/from XDR");
        assert!(client.try_serialized(&10).is_err());
        used(0, "rollback bad XDR encode");
        assert!(
            client.order(),
            "{compiler} evaluated the key conversion before the value expression"
        );
        used(1, "key after arguments");
        assert_eq!(client.eager(), 5);
        used(1, "decoder before eager default");
        assert!(client.try_generated(&responder, &1).is_err());
        used(0, "trapping client decoder rolled back");
        assert!(client.try_generated(&responder, &9).is_err());
        used(
            0,
            "invalid argument traps before even a fallible invocation",
        );
        for (mode, expected, count) in [
            (0, 7, 1),
            (2, 7, 1),
            (3, 10, 1),
            (4, 10, 1),
            (5, 73, 0),
            (6, 100 + bad, 0),
            (7, 200 + invalid, 0),
            (8, 3, 2),
            (10, 6, 2),
            (11, 10, 0),
        ] {
            assert_eq!(
                client.generated(&responder, &mode),
                expected,
                "{compiler} generated client mode {mode}"
            );
            used(count, "generated client decoder");
        }
        for mode in 0..4 {
            for (method, expected, count) in [
                ("small", 7, 1),
                ("large", 10, 1),
                ("other", 10, 1),
                ("reject", 73, 0),
            ] {
                let symbol = Symbol::new(&e, method);
                if mode == 0 && method != "small" {
                    assert!(client.try_caller(&responder, &symbol, &mode).is_err());
                    used(0, "trapping invocation");
                } else {
                    let expected = match (method, mode) {
                        ("reject", 2) => 100 + bad,
                        ("reject", 3) => 200 + invalid,
                        _ => expected,
                    };
                    assert_eq!(
                        client.caller(&responder, &symbol, &mode),
                        expected,
                        "{compiler} {method} mode {mode}"
                    );
                    used(count, "typed call channel");
                }
            }
        }
    }
}
