//! Use distinct instances as the two client targets, then inspect the
//! event recorded by the host independently of the contract's return.
use soroban_sdk::{
    contractclient,
    testutils::{EnvTestConfig, Events as _},
    xdr::{ContractEventBody, ScVal, ToXdr},
    Address, Env, Error, IntoVal, Map, Symbol, TryFromVal, Val, Vec,
};

#[expect(
    dead_code,
    reason = "this interface only generates the independent test client"
)]
#[contractclient(name = "WarehouseClient")]
pub trait Warehouse {
    fn batches(n: u32) -> u32;
    fn scales() -> (u32, u32, u32, u32, u32);
    fn stage(e: Env, pending: Option<u32>) -> (bool, u32, bool, bool);
    fn read(e: Env, key: u32) -> u32;
    fn quoted(owner: Address, n: i128, until: u32) -> (i128, u32, u32, u32);
    fn put(e: Env, key: u32, units: u32) -> (u32, u32, u32, u32);
    fn pair(e: Env, a: Address, b: Address, key: u32) -> (u32, u32, u32);
    fn notice(e: Env, key: u32, units: u32) -> (u32, u32, u32, Val);
    fn approve(e: Env, to: Address, amount: Option<u32>, include: bool) -> (bool, Val, Vec<Val>);
    fn tags(e: Env, yes: bool) -> (u32, u32, u32, Val, Vec<Val>);
    fn swap(
        e: Env,
        buyer: Address,
        seller: Address,
        amount: i128,
        until: Option<u32>,
    ) -> (u32, Val, Vec<Val>);
    fn offer(e: Env, owner: Address, units: u32, active: bool) -> (u32, Val, bool);
    fn relay(e: Env, key: u32, units: u32) -> (u32, u32, u32, Val);
}

#[test]
fn borrowed_tuple_event_receipts_keep_order_and_option_placement() {
    for (compiler, wasm) in super::independent_guests(
        include_str!("owned_handles.rs"),
        "RATTLE_OWNED_HANDLES_WASM",
    ) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let client = || WarehouseClient::new(&e, &e.register(wasm.as_slice(), ()));
        let buyer = client().address;
        let seller = client().address;
        for (amount, until) in [
            (i128::MIN, None),
            (0, Some(0u32)),
            (i128::MAX, Some(u32::MAX)),
        ] {
            let warehouse = client();
            let (visits, data, topics) = warehouse.swap(&buyer, &seller, &amount, &until);
            assert_eq!(visits, 2, "{compiler} field evaluation order");
            // The absent last component still occupies a Void slot.
            let expected = (buyer.clone(), seller.clone(), amount, until).to_xdr(&e);
            assert_eq!(data.to_xdr(&e), expected, "{compiler} swap data");
            let receipt = e.events().all().filter_by_contract(&warehouse.address);
            assert_eq!(receipt.events().len(), 1);
            let ContractEventBody::V0(body) = &receipt.events()[0].body;
            let [ScVal::Symbol(prefix), vault] = body.topics.as_slice() else {
                panic!("{compiler} wrong swap topics");
            };
            assert_eq!(prefix.0.as_slice(), b"swap");
            assert_eq!(
                *vault,
                ScVal::try_from_val(&e, &warehouse.address.to_val()).unwrap()
            );
            assert_eq!(topics.len(), 2);
            for (i, topic) in topics.iter().enumerate() {
                assert_eq!(ScVal::try_from_val(&e, &topic).unwrap(), body.topics[i]);
            }
            assert_eq!(ScVal::try_from_val(&e, &data).unwrap(), body.data);
        }
        for active in [false, true] {
            let warehouse = client();
            let units = 29u32;
            let (visits, data, present) = warehouse.offer(&buyer, &units, &active);
            assert_eq!(present, active, "{compiler} Some(&Void) after publication");
            assert_eq!(
                visits,
                u32::from(active),
                "{compiler} optional payload evaluation"
            );
            // In the sparse map, None around the entire tuple omits the key.
            let mut expected = Map::<Symbol, Val>::new(&e);
            if active {
                expected.set(
                    Symbol::new(&e, "details"),
                    (buyer.clone(), units, Val::from_void().to_val()).into_val(&e),
                );
            }
            assert_eq!(
                data.to_xdr(&e),
                expected.to_xdr(&e),
                "{compiler} offer data"
            );
            let receipt = e.events().all().filter_by_contract(&warehouse.address);
            assert_eq!(receipt.events().len(), 1);
            let ContractEventBody::V0(body) = &receipt.events()[0].body;
            let [ScVal::Symbol(prefix)] = body.topics.as_slice() else {
                panic!("{compiler} wrong offer topics");
            };
            assert_eq!(prefix.0.as_slice(), b"offer");
            assert_eq!(ScVal::try_from_val(&e, &data).unwrap(), body.data);
        }
    }
}

#[test]
fn owned_services_clients_and_event_fields_capture_arguments_once() {
    for (compiler, wasm) in super::independent_guests(
        include_str!("owned_handles.rs"),
        "RATTLE_OWNED_HANDLES_WASM",
    ) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let client = || WarehouseClient::new(&e, &e.register(wasm.as_slice(), ()));
        let a = client();
        let b = client();
        let relay = client();
        let stock = client();
        assert_eq!(
            stock.scales(),
            (5, 10, 100, 23, 20),
            "{compiler} trait constants"
        );
        for n in [0, 9, 10, 99, 100, 999, u32::MAX] {
            assert_eq!(stock.batches(&n), n / 10, "{compiler} batches of {n}");
        }
        assert_eq!(
            stock.stage(&None),
            (false, 0, true, true),
            "{compiler} default"
        );
        for n in [17, u32::MAX, 0] {
            let expected = (true, n, true, true);
            assert_eq!(stock.stage(&Some(n)), expected, "{compiler} saved");
            assert_eq!(stock.stage(&None), expected, "{compiler} retained");
        }
        for (n, end) in [(0, 0), (-3, 41), (i128::MAX, u32::MAX), (i128::MIN, 44)] {
            assert_eq!(
                relay.quoted(&a.address, &n, &end),
                (n, end, end, end),
                "{compiler} argument fields"
            );
        }
        assert_eq!(a.put(&3, &11), (0, 11, 11, 11), "{compiler} created");
        assert_eq!(a.put(&3, &29), (11, 29, 29, 29), "{compiler} replaced");
        assert_eq!(b.put(&3, &51), (0, 51, 51, 51), "{compiler} isolated");
        assert_eq!(relay.read(&3), 0);
        assert_eq!(relay.pair(&a.address, &b.address, &3), (29, 51, 1));
        assert_eq!(relay.pair(&b.address, &a.address, &3), (51, 29, 1));

        // The event omits the void note, but the nested record is dense.
        let mut label = Map::<Symbol, Val>::new(&e);
        label.set(Symbol::new(&e, "note"), Val::from_void().to_val());
        let mut expected = Map::<Symbol, Val>::new(&e);
        expected.set(Symbol::new(&e, "label"), label.to_val());
        expected.set(
            Symbol::new(&e, "reply"),
            Error::from_contract_error(7).to_val(),
        );
        let expected = expected.to_xdr(&e);
        for (yes, bits) in [(false, 0), (true, 63)] {
            let warehouse = client();
            let (before, after, visits, data, topics) = warehouse.tags(&yes);
            assert_eq!(
                (before, after, visits),
                (bits, bits, 1),
                "{compiler} tags {yes}"
            );
            assert_eq!(data.to_xdr(&e), expected, "{compiler} data");
            let events = e.events().all().filter_by_contract(&warehouse.address);
            assert_eq!(events.events().len(), 1);
            let ContractEventBody::V0(body) = &events.events()[0].body;
            let [ScVal::Symbol(prefix), ScVal::Void] = body.topics.as_slice() else {
                panic!("{compiler} wrong tag topics");
            };
            assert_eq!(prefix.0.as_slice(), b"seen");
            assert_eq!(topics.len(), 2);
            for (i, topic) in topics.iter().enumerate() {
                assert_eq!(ScVal::try_from_val(&e, &topic).unwrap(), body.topics[i]);
            }
            assert_eq!(ScVal::try_from_val(&e, &data).unwrap(), body.data);
        }

        // A missing topic occupies its slot. Sparse data omits both
        // None and Some(&Void), despite the latter still being present
        // on the Rust event when its fields are read after publication.
        for include in [false, true] {
            for amount in [None, Some(0), Some(u32::MAX)] {
                let warehouse = client();
                let (present, data, topics) = warehouse.approve(&a.address, &amount, &include);
                assert!(present, "{compiler} lost the borrowed Val discriminant");
                let mut expected = Map::<Symbol, Val>::new(&e);
                if include {
                    expected.set(Symbol::new(&e, "spender"), a.address.to_val());
                }
                if let Some(n) = amount {
                    expected.set(Symbol::new(&e, "amount"), Val::from_u32(n).to_val());
                }
                assert_eq!(
                    data.to_xdr(&e),
                    expected.to_xdr(&e),
                    "{compiler} sparse data"
                );
                let events = e.events().all().filter_by_contract(&warehouse.address);
                assert_eq!(events.events().len(), 1);
                let ContractEventBody::V0(body) = &events.events()[0].body;
                let [ScVal::Symbol(prefix), revision] = body.topics.as_slice() else {
                    panic!("{compiler} wrong approval topics");
                };
                assert_eq!(prefix.0.as_slice(), b"approval");
                assert_eq!(*revision, if include { ScVal::U32(7) } else { ScVal::Void });
                assert_eq!(topics.len(), 2);
                for (i, topic) in topics.iter().enumerate() {
                    assert_eq!(ScVal::try_from_val(&e, &topic).unwrap(), body.topics[i]);
                }
                assert_eq!(ScVal::try_from_val(&e, &data).unwrap(), body.data);
            }
        }

        for direct in [false, true] {
            let warehouse = client();
            let (key, units, visits, data) = if direct {
                warehouse.relay(&3, &29)
            } else {
                warehouse.notice(&3, &29)
            };
            assert_eq!((key, units, visits), (3, 29, if direct { 2 } else { 1 }));
            assert_eq!(data.to_xdr(&e), 29u32.to_xdr(&e));
            let events = e.events().all().filter_by_contract(&warehouse.address);
            assert_eq!(events.events().len(), 1);
            let ContractEventBody::V0(body) = &events.events()[0].body;
            let [ScVal::Symbol(prefix), ScVal::U32(1), ScVal::U32(3)] = body.topics.as_slice()
            else {
                panic!("{compiler} wrong topic list");
            };
            assert_eq!(prefix.0.as_slice(), b"stock");
            assert_eq!(body.data, ScVal::U32(29));
        }
    }
}
