//! Interoperate with the SDK at the Val boundary on a real Soroban host.
use rattle_soroban::{compile, verifier::verify};
use soroban_sdk::{
    contractclient, contracttype, map,
    testutils::{Address as _, EnvTestConfig, MuxedAddress as _},
    vec, Address, Bytes, BytesN, Duration, Env, Error, IntoVal, Map, MuxedAddress, String, Symbol,
    Timepoint, TryFromVal, Val, Vec, I256, U256,
};
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq)]
#[contracttype]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
#[derive(Clone, Debug, PartialEq)]
#[contracttype]
pub struct Rate(pub i128, pub u32);
#[derive(Clone, Debug, PartialEq)]
#[contracttype]
pub enum Shape {
    Empty,
    At(Point),
    Line(Point, Point),
}

#[contractclient(name = "ValuesClient")]
pub trait Values {
    fn flag(e: Env, x: bool) -> bool;
    fn word(e: Env, x: u32) -> u32;
    fn signed(e: Env, x: i32) -> i32;
    fn large(e: Env, x: u64) -> u64;
    fn delta(e: Env, x: i64) -> i64;
    fn weight(e: Env, x: u128) -> u128;
    fn amount(e: Env, x: i128) -> i128;
    fn wide(e: Env, x: U256) -> U256;
    fn offset(e: Env, x: I256) -> I256;
    fn at(e: Env, x: Timepoint) -> Timepoint;
    fn period(e: Env, x: Duration) -> Duration;
    fn text(e: Env, x: String) -> String;
    fn key(e: Env, x: Symbol) -> Symbol;
    fn raw(e: Env, x: Bytes) -> Bytes;
    fn hash(e: Env, x: BytesN<32>) -> BytesN<32>;
    fn account(e: Env, x: Address) -> Address;
    fn muxed(e: Env, x: MuxedAddress) -> MuxedAddress;
    fn token(e: Env, x: Val) -> Val;
    fn unit(e: Env, x: ());
    fn problem(e: Env, x: Error) -> bool;
    fn sequence(e: Env, x: Vec<i128>) -> Vec<i128>;
    fn counts(e: Env, x: Map<Symbol, u32>) -> Map<Symbol, u32>;
    fn first_amount(e: Env, values: Map<Address, Val>) -> i128;
    fn first_value(e: Env, values: Vec<Val>) -> Option<Val>;
    fn optional(e: Env, x: Option<u64>) -> Option<u64>;
    fn pair(e: Env, x: (u32, bool)) -> (u32, bool);
    fn shape(e: Env, x: Shape) -> Shape;
    fn rescale(e: Env, value: Rate, places: u32) -> Rate;
}

#[test]
fn an_existing_void_element_cannot_look_like_a_missing_element() {
    let (e, id) = contract();
    let values: Vec<Val> = vec![&e, ().into_val(&e)];
    assert!(ValuesClient::new(&e, &id).try_first_value(&values).is_err());
}

#[test]
fn an_empty_dynamic_vector_returns_none() {
    let (e, id) = contract();
    assert!(ValuesClient::new(&e, &id)
        .first_value(&Vec::new(&e))
        .is_none());
}

#[test]
fn a_boxed_false_is_a_present_value() {
    let (e, id) = contract();
    let values: Vec<Val> = vec![&e, false.into_val(&e)];
    let first = ValuesClient::new(&e, &id).first_value(&values).unwrap();
    assert!(!bool::try_from_val(&e, &first).unwrap());
}

#[test]
fn a_position_lookup_checks_the_dynamic_values_actual_tag() {
    let (e, id) = contract();
    let entries: Map<Address, Val> = map![&e, (Address::generate(&e), 42u32.into_val(&e))];
    assert!(ValuesClient::new(&e, &id)
        .try_first_amount(&entries)
        .is_err());
}

#[test]
fn a_correctly_tagged_dynamic_amount_can_be_read_by_position() {
    let (e, id) = contract();
    let entries: Map<Address, Val> = map![&e, (Address::generate(&e), i128::MAX.into_val(&e))];
    assert_eq!(ValuesClient::new(&e, &id).first_amount(&entries), i128::MAX);
}

fn contract() -> (Env, Address) {
    static WASM: LazyLock<std::vec::Vec<u8>> = LazyLock::new(|| {
        let a = compile(include_str!("../../fixtures/builtins.rt"), true).unwrap();
        verify(&a.wasm, &a.checks.unwrap().contracts, None).unwrap();
        a.wasm
    });
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let id = env.register(WASM.as_slice(), ());
    (env, id)
}

#[test]
fn booleans_and_void_have_distinct_wire_tags() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    assert!(c.flag(&true));
    assert!(!c.flag(&false));
    c.unit(&());
    assert!(e
        .try_invoke_contract::<(), Error>(
            &id,
            &Symbol::new(&e, "unit"),
            vec![&e, false.into_val(&e)]
        )
        .is_err());
}

#[test]
fn a_raw_val_round_trips_without_changing_its_type() {
    let (e, id) = contract();
    let v = ValuesClient::new(&e, &id).token(&42_i128.into_val(&e));
    assert_eq!(i128::try_from_val(&e, &v).unwrap(), 42);
    assert!(u64::try_from_val(&e, &v).is_err());
}

#[test]
fn a_protocol_error_is_a_valid_typed_input() {
    let (e, id) = contract();
    assert!(ValuesClient::new(&e, &id).problem(&Error::from_contract_error(7)));
}

#[test]
fn result_success_is_the_unwrapped_soroban_value() {
    let (e, id) = contract();
    let value = e.invoke_contract::<u32>(
        &id,
        &Symbol::new(&e, "choice"),
        vec![&e, 37_u32.into_val(&e)],
    );
    assert_eq!(value, 37);
}

#[test]
fn wrong_width_is_rejected_at_entry() {
    let (e, id) = contract();
    let args = vec![&e, 1_i128.into_val(&e)];
    assert!(e
        .try_invoke_contract::<u128, Error>(&id, &Symbol::new(&e, "weight"), args)
        .is_err());
}

#[test]
fn signed_and_unsigned_values_preserve_the_full_32_bits() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    assert_eq!(c.word(&u32::MAX), u32::MAX);
    assert_eq!(c.signed(&i32::MIN), i32::MIN);
}

#[test]
fn signed_and_unsigned_objects_preserve_the_full_64_bits() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    assert_eq!(c.large(&u64::MAX), u64::MAX);
    assert_eq!(c.delta(&i64::MIN), i64::MIN);
}

#[test]
fn signed_and_unsigned_objects_preserve_the_full_128_bits() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    assert_eq!(c.weight(&u128::MAX), u128::MAX);
    assert_eq!(c.amount(&i128::MIN), i128::MIN);
}

#[test]
fn signed_and_unsigned_objects_preserve_the_full_256_bits() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    let max = U256::max_value(&e);
    let min = I256::min_value(&e);
    assert_eq!(c.wide(&max), max);
    assert_eq!(c.offset(&min), min);
}

#[test]
fn timepoint_and_duration_use_their_own_object_tags() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    let t = Timepoint::from_unix(&e, u64::MAX);
    let d = Duration::from_seconds(&e, u64::MAX);
    assert_eq!(c.at(&t), t);
    assert_eq!(c.period(&d), d);
}

#[test]
fn short_and_long_symbols_round_trip() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    let a = Symbol::new(&e, "token");
    let b = Symbol::new(&e, "A_long_symbol_12");
    assert_eq!(c.key(&a), a);
    assert_eq!(c.key(&b), b);
}

#[test]
fn strings_and_arbitrary_bytes_keep_their_wire_representation() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    let a = String::from_str(&e, "café");
    let b = Bytes::from_slice(&e, &[0, 0xff, 1]);
    assert_eq!(c.text(&a), a);
    assert_eq!(c.raw(&b), b);
}

#[test]
fn a_fixed_byte_array_checks_the_length_of_an_untyped_wire_object() {
    let (e, id) = contract();
    let digest = BytesN::from_array(&e, &[4; 32]);
    assert_eq!(ValuesClient::new(&e, &id).hash(&digest), digest);
    let short = Bytes::from_slice(&e, &[4; 31]);
    let args = vec![&e, short.into_val(&e)];
    assert!(e
        .try_invoke_contract::<BytesN<32>, Error>(&id, &Symbol::new(&e, "hash"), args)
        .is_err());
}

#[test]
fn muxed_addresses_retain_the_id_and_accept_a_plain_address() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    let a = Address::generate(&e);
    assert_eq!(c.account(&a), a);
    let muxed = MuxedAddress::new(&a, 42);
    assert_eq!(c.muxed(&muxed).address(), a);
    assert_eq!(c.muxed(&muxed).id(), Some(42));
    let plain = MuxedAddress::from(a);
    assert_eq!(c.muxed(&plain).id(), None);
}

#[test]
fn maps_and_vectors_use_the_sdk_key_and_element_types() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    let xs = vec![&e, 10_i128, -1_i128];
    let ys = map![&e, (Symbol::new(&e, "token"), 33u32)];
    assert_eq!(c.sequence(&xs), xs);
    assert_eq!(c.counts(&ys), ys);
}

#[test]
fn option_none_is_separate_from_the_numeric_value_zero() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    assert_eq!(c.optional(&None), None);
    assert_eq!(c.optional(&Some(0)), Some(0));
}

#[test]
fn tuples_are_vectors_of_the_declared_length() {
    let (e, id) = contract();
    assert_eq!(ValuesClient::new(&e, &id).pair(&(42, true)), (42, true));
    let args = vec![&e, (42u32,).into_val(&e)];
    assert!(e
        .try_invoke_contract::<(u32, bool), Error>(&id, &Symbol::new(&e, "pair"), args)
        .is_err());
}

#[test]
fn the_sdk_decodes_union_cases_with_record_payloads() {
    let (e, id) = contract();
    let c = ValuesClient::new(&e, &id);
    let a = Point { x: 7, y: -4 };
    let b = Point { x: 1, y: 0 };
    let line = Shape::Line(a, b);
    assert_eq!(c.shape(&line), line);
    assert_eq!(c.shape(&Shape::Empty), Shape::Empty);
}

#[test]
fn a_named_tuple_uses_the_sdk_vector_representation() {
    let (e, id) = contract();
    let rate = ValuesClient::new(&e, &id).rescale(&Rate(-123, 2), &7);
    assert_eq!(rate, Rate(-123, 7));
}

#[test]
fn a_malformed_tuple_cannot_cross_a_public_entry_as_an_opaque_value() {
    let (e, id) = contract();
    let args = vec![&e, (42_u32, 1_u32).into_val(&e)];
    assert!(e
        .try_invoke_contract::<Val, Error>(&id, &Symbol::new(&e, "pair"), args)
        .is_err());
}

#[test]
fn a_malformed_union_payload_is_checked_even_if_the_contract_returns_it_unchanged() {
    let (e, id) = contract();
    let point = map![
        &e,
        (Symbol::new(&e, "x"), 3u32),
        (Symbol::new(&e, "y"), 4u32)
    ];
    let args = vec![&e, (Symbol::new(&e, "At"), point).into_val(&e)];
    assert!(e
        .try_invoke_contract::<Val, Error>(&id, &Symbol::new(&e, "shape"), args)
        .is_err());
}

#[test]
fn the_environment_does_not_consume_a_slot_in_a_full_width_invocation() {
    let inputs = (0..32)
        .map(|i| format!("a{i}: u32"))
        .collect::<std::vec::Vec<_>>()
        .join(", ");
    let source = format!(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract, contractimpl, Env}};
        #[contract] pub struct Test;
        #[contractimpl] impl Test {{
            pub fn last(env: Env, {inputs}) -> u32
                reads {{}}
                ensures {{ result == a31 }}
            {{ a31 }}
        }}"#
    );
    let contract = compile(&source, true).unwrap();
    verify(&contract.wasm, &contract.checks.unwrap().contracts, None).unwrap();
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let id = env.register(contract.wasm.as_slice(), ());
    let mut args = Vec::<Val>::new(&env);
    for n in 0..32u32 {
        args.push_back(n.into_val(&env));
    }
    assert_eq!(
        env.invoke_contract::<u32>(&id, &Symbol::new(&env, "last"), args),
        31
    );
}

#[test]
fn a_zero_filled_value_survives_repeated_tuple_packing() {
    let source = r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{bytesn, contract, contractimpl, BytesN, Env};
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn pair(env: Env, units: u32) -> (u32, BytesN<4>)
                reads {}
                ensures { result.0 == units }
            { (units, bytesn!(&env, 0x00000000)) }
        }"#;
    let contract = compile(source, true).unwrap();
    verify(&contract.wasm, &contract.checks.unwrap().contracts, None).unwrap();
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let id = env.register(contract.wasm.as_slice(), ());
    let method = Symbol::new(&env, "pair");
    let first = env.invoke_contract::<(u32, BytesN<4>)>(&id, &method, (u32::MAX,).into_val(&env));
    assert_eq!(first, (u32::MAX, BytesN::from_array(&env, &[0; 4])));
    let next = env.invoke_contract::<(u32, BytesN<4>)>(&id, &method, (42u32,).into_val(&env));
    assert_eq!(next, (42u32, BytesN::from_array(&env, &[0; 4])));
}

#[path = "values/borrowed_store.rs"]
mod borrowed_store;
#[path = "values/byte_store.rs"]
mod byte_store;
#[path = "values/heap_slice.rs"]
mod heap_slice;
#[path = "values/inferred.rs"]
mod inferred;
#[path = "values/inferred_get.rs"]
mod inferred_get;
#[path = "values/optional_inputs.rs"]
mod optional_inputs;
#[path = "values/roster.rs"]
mod roster;
#[path = "values/tuple_args.rs"]
mod tuple_args;
#[path = "values/wire.rs"]
mod wire;
