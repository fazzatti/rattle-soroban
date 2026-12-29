//! Each source runs as a guest so Rust and Rattle receive identical host
//! interfaces. Inspect the event and child storage separately from the reply.
use super::independent_guests;
use rattle_soroban::compile_unverified;
use soroban_sdk::{
    contractclient, symbol_short,
    testutils::{EnvTestConfig, Events as _},
    xdr::{ContractEventBody, ScVal, ToXdr},
    Address, Bytes, BytesN, Env, IntoVal, Val, Vec,
};

fn env() -> Env {
    Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    })
}

fn event(e: &Env, id: &Address) -> (std::vec::Vec<ScVal>, ScVal) {
    let events = e.events().all().filter_by_contract(id);
    assert_eq!(events.events().len(), 1);
    let ContractEventBody::V0(body) = &events.events()[0].body;
    (body.topics.as_slice().to_vec(), body.data.clone())
}

#[allow(dead_code)]
#[contractclient(name = "RegistryClient")]
trait Registry {
    fn post(e: Env, n: u32) -> u32;
    fn install(e: Env, wasm: BytesN<32>, salt: BytesN<32>, n: u32) -> Address;
    fn fields(e: Env, n: u32, vector: bool) -> u32;
    fn reject(e: Env, late: bool);
    fn refuse(e: Env, missing: BytesN<32>, stage: u32) -> Address;
    fn staged(e: Env, wasm: BytesN<32>, salt: BytesN<32>, n: u32, mode: u32) -> Address;
    fn tagged(e: Env, wasm: BytesN<32>, salt: BytesN<32>, n: u32) -> Address;
    fn take(n: u32) -> (u32, u32, u32, u32, u32);
}

#[test]
fn topics_delay_private_conversions_but_reuse_already_encoded_vectors() {
    for (compiler, bytes) in independent_guests(
        include_str!("argument_markers.rs"),
        "RATTLE_ARGUMENT_MARKERS_WASM",
    ) {
        let e = env();
        let n = 73;
        for (vector, topics) in [
            (false, vec![ScVal::U32(8), ScVal::U32(n)]),
            (true, vec![ScVal::U32(3)]),
        ] {
            let id = e.register(bytes.as_slice(), ());
            let c = RegistryClient::new(&e, &id);
            assert_eq!(c.fields(&n, &vector), 1, "{compiler} conversion count");
            assert_eq!(event(&e, &id), (topics, ScVal::U32(n)), "{compiler}");
        }
        let id = e.register(bytes.as_slice(), ());
        let c = RegistryClient::new(&e, &id);
        for (late, code) in [(false, 7), (true, 9)] {
            assert_eq!(
                c.try_reject(&late),
                Err(Ok(soroban_sdk::Error::from_contract_error(code))),
                "{compiler} later argument fails first"
            );
            e.as_contract(&id, || assert!(!e.storage().instance().has(&9u32)));
        }
        let missing = BytesN::from_array(&e, &[0; 32]);
        for (stage, code) in [(0, 11), (1, 9), (2, 7)] {
            assert_eq!(
                c.try_refuse(&missing, &stage),
                Err(Ok(soroban_sdk::Error::from_contract_error(code))),
                "{compiler} constructor failure stage {stage}"
            );
            e.as_contract(&id, || assert!(!e.storage().instance().has(&9u32)));
        }
    }
}

#[test]
fn argument_markers_keep_source_order_and_the_constructor_receives_both_words() {
    let child = compile_unverified(
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,Env};
        #[contract] pub struct Child;
        #[contractimpl] impl Child {
            pub fn __constructor(e:Env, left:u32,right:u32){
                e.storage().instance().set(&0u32,&(left,right));
            }
            pub fn read(e:Env)->(u32,u32){ e.storage().instance().get(&0u32).unwrap() }
        }"#,
    )
    .unwrap()
    .wasm;
    for (compiler, bytes) in independent_guests(
        include_str!("argument_markers.rs"),
        "RATTLE_ARGUMENT_MARKERS_WASM",
    ) {
        let e = env();
        let id = e.register(bytes.as_slice(), ());
        let c = RegistryClient::new(&e, &id);
        let n = 73;
        assert_eq!(c.post(&n), 32, "{compiler}");
        assert_eq!(
            event(&e, &id),
            (vec![ScVal::U32(n), ScVal::U32(31)], ScVal::U32(n))
        );
        let hash = e.deployer().upload_contract_wasm(child.as_slice());
        let salt = BytesN::from_array(&e, &[23; 32]);
        let deployed = c.install(&hash, &salt, &n);
        assert_eq!(
            deployed,
            e.deployer().with_address(id, salt).deployed_address()
        );
        let value: (u32, u32) = e.invoke_contract(&deployed, &symbol_short!("read"), Vec::new(&e));
        assert_eq!(value, (n, 32), "{compiler} arguments");
        for (mode, left) in [(0u32, 8), (1, 8), (2, 1), (3, 8)] {
            let salt = BytesN::from_array(&e, &[31 + mode as u8; 32]);
            let deployed = c.staged(&hash, &salt, &n, &mode);
            let value: (u32, u32) =
                e.invoke_contract(&deployed, &symbol_short!("read"), Vec::new(&e));
            assert_eq!(value, (left, n), "{compiler} constructor mode {mode}");
        }
        // The pinned host assigns consecutive even relative handles.
        // Between evaluating the last argument and entering its converter,
        // the SDK must create the executable tag. It accounts for one slot
        // between the two observed Bytes objects.
        let salt = BytesN::from_array(&e, &[41; 32]);
        let deployed = c.tagged(&hash, &salt, &n);
        let value: (u32, u32) = e.invoke_contract(&deployed, &symbol_short!("read"), Vec::new(&e));
        assert_eq!(value, (4, n), "{compiler} tag before conversion");
        for n in [0, 91, u32::MAX - 4, u32::MAX] {
            assert_eq!(
                c.take(&n),
                (
                    n.saturating_add(1),
                    n.saturating_add(4),
                    n,
                    n.saturating_add(7),
                    n
                ),
                "{compiler} custom unwrap"
            );
        }
    }
}

#[test]
fn local_generators_consume_one_seeded_stream_including_the_trailing_draw() {
    type Sample = (u64, u64, u64, Bytes, Vec<u32>, Vec<u32>, Vec<u32>, u64, u64);
    let mut reference = None;
    let mut generic_reference = None;
    for (compiler, bytes) in
        independent_guests(include_str!("prng_local.rs"), "RATTLE_PRNG_LOCAL_WASM")
    {
        let e = env();
        let id = e.register(bytes.as_slice(), ());
        let sample: Sample = e.invoke_contract(&id, &symbol_short!("sample"), Vec::new(&e));
        assert!((1..=1000).contains(&sample.1) && (11..18).contains(&sample.2));
        assert_eq!(sample.3.len(), 5);
        for deck in [&sample.4, &sample.5, &sample.6] {
            let mut cards = deck.iter().collect::<std::vec::Vec<_>>();
            cards.sort_unstable();
            assert_eq!(cards, [3, 5, 7, 9]);
        }
        assert!((40..=45).contains(&sample.7));
        let payload = sample.to_xdr(&e).iter().collect::<std::vec::Vec<_>>();
        if let Some(first) = &reference {
            assert_eq!(first, &payload, "{compiler} draw sequence");
        }
        reference = Some(payload);
        let generic: (u64, u64, u64, u64, u64) =
            e.invoke_contract(&id, &symbol_short!("generic"), Vec::new(&e));
        assert_eq!(generic.0, 60, "{compiler} length plus bound");
        assert!((5..=11).contains(&generic.1));
        assert!((51..=59).contains(&generic.2));
        assert!((100..=120).contains(&generic.3));
        if let Some(first) = &generic_reference {
            assert_eq!(first, &generic, "{compiler} generic draw sequence");
        }
        generic_reference = Some(generic);
    }
}

#[allow(dead_code)]
#[contractclient(name = "ExtensionClient")]
trait Extension {
    fn encode(e: Env, n: u32, mode: u32) -> Bytes;
    fn decode(e: Env, b: Bytes, mode: u32) -> (bool, u32);
    fn issue(e: Env, n: u32, mode: u32) -> (u32, u32);
    fn parts(e: Env, n: u32) -> (Vec<Val>, Val);
}

#[test]
fn private_xdr_uses_the_declared_codec_and_error_type() {
    for (compiler, bytes) in independent_guests(
        include_str!("extension_methods.rs"),
        "RATTLE_EXTENSION_METHODS_WASM",
    ) {
        let e = env();
        let c = ExtensionClient::new(&e, &e.register(bytes.as_slice(), ()));
        for n in [0u32, 1, 0x1234abcd, u32::MAX] {
            let [a, b, d, f] = n.to_be_bytes();
            let expected = Bytes::from_array(&e, &[0xb1, a, b, d, f]);
            for mode in 0..5 {
                assert_eq!(c.encode(&n, &mode), expected, "{compiler} encode {mode}");
                assert_eq!(c.decode(&expected, &mode), (true, n));
                assert_eq!(
                    c.decode(&Bytes::from_array(&e, &[0xb1, 1]), &mode),
                    (false, 1)
                );
                assert_eq!(
                    c.decode(&Bytes::from_array(&e, &[0xb0, a, b, d, f]), &mode),
                    (false, 2)
                );
            }
        }
    }
}

#[test]
fn event_default_override_and_publish_event_keep_their_distinct_evaluation_order() {
    for (compiler, bytes) in independent_guests(
        include_str!("extension_methods.rs"),
        "RATTLE_EXTENSION_METHODS_WASM",
    ) {
        let e = env();
        let make = || ExtensionClient::new(&e, &e.register(bytes.as_slice(), ()));
        let n = 29;
        for mode in 0..8 {
            let c = make();
            let status = c.issue(&n, &mode);
            let (topics, data) = event(&e, &c.address);
            if mode == 6 {
                assert_eq!(status, (0, 1));
                let [ScVal::Symbol(name)] = topics.as_slice() else {
                    panic!("{compiler} unexpected override topics")
                };
                assert_eq!(name.0.as_slice(), b"alt");
                assert_eq!(data, ScVal::U32(n));
            } else {
                let v = n + u32::from(mode == 5);
                assert_eq!(status, (8, 1), "{compiler} {mode}");
                let [ScVal::Symbol(name), ScVal::U32(number), ScVal::U32(7)] = topics.as_slice()
                else {
                    panic!("{compiler} invalid default topics {topics:?}")
                };
                assert_eq!(name.0.as_slice(), b"badge");
                assert_eq!(*number, v);
                assert_eq!(
                    data,
                    ScVal::Vec(Some(vec![ScVal::U32(v), ScVal::U32(8)].try_into().unwrap()))
                );
            }
        }
        let (topics, data) = make().parts(&n);
        let expected: Vec<Val> = (symbol_short!("badge"), n, 0u32).into_val(&e);
        assert_eq!(topics.to_xdr(&e), expected.to_xdr(&e));
        assert_eq!(data.to_xdr(&e), (n, 1u32).to_xdr(&e));
    }
}

// The built SDK guest projects the field type from a later alias.
// This client independently declares the expected wire shape.
#[soroban_sdk::contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    pub n: u32,
}

#[allow(dead_code)]
#[contractclient(name = "CodecsClient")]
trait Codecs {
    fn markers(e: Env, raw: Val) -> (bool, Report, u32);
    fn packet(e: Env, n: u32, flag: bool) -> (u32, bool, u32, bool);
    fn slot(e: Env, raw: Val, index: u32) -> (bool, Option<u32>);
    fn bucket(e: Env, n: u32) -> (u32, bool);
    fn store(e: Env, n: u32) -> (Option<u32>, u32, bool);
    fn xdr(e: Env, n: u32) -> (Bytes, u32);
}

#[test]
fn generic_codecs_keep_instantiations_and_absent_slots_distinct() {
    for (compiler, bytes) in independent_guests(
        include_str!("generic_codecs.rs"),
        "RATTLE_GENERIC_CODECS_WASM",
    ) {
        let e = env();
        let id = e.register(bytes.as_slice(), ());
        let c = CodecsClient::new(&e, &id);
        let sequence = e.ledger().sequence();
        let wrong = soroban_sdk::Error::from(soroban_sdk::ConversionError).get_code();
        for raw in [
            true.into_val(&e),
            ().into_val(&e),
            (-1i32).into_val(&e),
            symbol_short!("entry").into_val(&e),
        ] {
            assert_eq!(
                c.markers(&raw),
                (false, Report { n: wrong }, sequence),
                "{compiler} error marker"
            );
        }
        for n in [0u32, 1, 37, u32::MAX] {
            assert_eq!(
                c.markers(&n.into_val(&e)),
                (true, Report { n }, sequence),
                "{compiler} generic value"
            );
            for flag in [true, false] {
                assert_eq!(
                    c.packet(&n, &flag),
                    (n, flag, n, flag),
                    "{compiler} map types"
                );
            }
            assert_eq!(c.bucket(&n), (n, true), "{compiler} enum variants");
            assert_eq!(c.store(&n), (Some(n), n, true), "{compiler} optional value");
            e.as_contract(&id, || {
                assert_eq!(e.storage().instance().get::<_, Option<u32>>(&n), Some(None));
            });
            assert_eq!(c.xdr(&n), (n.to_xdr(&e), n), "{compiler} XDR");
            let row: Vec<Val> = (n, true, ()).into_val(&e);
            for (i, expected) in [
                (0, (true, Some(n))),
                (1, (false, None)),
                (2, (false, None)),
                (3, (true, None)),
                (u32::MAX, (true, None)),
            ] {
                assert_eq!(c.slot(&row.to_val(), &i), expected, "{compiler} at {i}");
            }
        }
    }
}
