//! Both Wasm builds must agree with fixed values, including the actual
//! stored XDR and the effects of a trapping conversion.
use soroban_sdk::{contractclient, testutils::EnvTestConfig, xdr::ToXdr, Bytes, Env, IntoVal, Val};

const SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../examples/quantity/quantity.rt"
));

#[allow(dead_code)]
#[contractclient(name = "StockClient")]
trait StockRoom {
    fn decode(e: Env, raw: Val) -> Option<u32>;
    fn encode(e: Env, units: u32) -> Val;
    fn set(e: Env, raw: Val) -> bool;
    fn get(e: Env) -> Option<u32>;
    fn fallback(e: Env, default: Val) -> u32;
    fn checked_read(e: Env, ticket: u32) -> u32;
    fn add(e: Env, units: u32) -> u32;
}

#[test]
fn handwritten_quantity_conversions_keep_one_u32_on_the_wire() {
    for (compiler, wasm) in super::emitted_guests(SOURCE) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let id = e.register(wasm.as_slice(), ());
        let stock = StockClient::new(&e, &id);
        let stored = |key: u32| {
            e.as_contract(&id, || e.storage().instance().get::<_, Val>(&key))
                .map(|raw| raw.to_xdr(&e))
        };
        let default: Val = 42u32.into_val(&e);
        assert_eq!(stock.get(), None, "{compiler} missing");
        assert_eq!(stock.fallback(&default), 42);
        assert!(stock.try_checked_read(&1).is_err());
        assert_eq!(stored(2), None, "{compiler} rolled back first ticket");
        assert_eq!(stock.add(&3), 3);
        assert_eq!(stock.add(&4), 7);
        assert_eq!(stored(1), Some(7u32.to_xdr(&e)));

        for n in [0u32, 37, 10_000] {
            let raw: Val = n.into_val(&e);
            assert_eq!(stock.decode(&raw), Some(n), "{compiler} named conversion");
            assert_eq!(stock.encode(&n).to_xdr(&e), n.to_xdr(&e));
            assert!(stock.set(&raw), "{compiler} blanket conversion");
            assert_eq!(stock.get(), Some(n));
            assert_eq!(stock.fallback(&default), n);
            assert_eq!(stored(1), Some(n.to_xdr(&e)), "{compiler} stored tag");
        }
        assert_eq!(stock.checked_read(&8), 10_000);
        assert_eq!(stored(2), Some(8u32.to_xdr(&e)));
        assert!(stock.try_add(&1).is_err(), "{compiler} invalid update");
        assert_eq!(stock.get(), Some(10_000));
        for n in [10_001u32, u32::MAX] {
            assert!(stock.try_encode(&n).is_err(), "{compiler} invalid output");
        }

        // A different tag, an existing Void and an out-of-range u32
        // must all be rejected, even when unwrap_or ignores its default.
        let invalid: [Val; 5] = [
            37i32.into_val(&e),
            false.into_val(&e),
            Bytes::from_slice(&e, b"37").to_val(),
            Val::VOID.to_val(),
            10_001u32.into_val(&e),
        ];
        for bad in invalid {
            assert_eq!(stock.decode(&bad), None);
            assert!(!stock.set(&bad));
            assert!(
                stock.try_fallback(&bad).is_err(),
                "{compiler} eager default"
            );
            assert_eq!(stored(1), Some(10_000u32.to_xdr(&e)));
        }

        // Model an incompatible write by an older contract. Only the
        // local host writes arbitrary values into the contract's storage.
        for bad in invalid {
            e.as_contract(&id, || e.storage().instance().set(&1u32, &bad));
            assert!(stock.try_get().is_err(), "{compiler} malformed entry");
            assert!(stock.try_fallback(&default).is_err());
            assert!(stock.try_add(&1).is_err());
            assert!(stock.try_checked_read(&9).is_err());
            assert_eq!(stored(1), Some(bad.to_xdr(&e)), "{compiler} kept bad entry");
            assert_eq!(
                stored(2),
                Some(8u32.to_xdr(&e)),
                "{compiler} ticket rollback"
            );
        }
        assert!(stock.set(&default));
        assert_eq!(stock.get(), Some(42), "{compiler} repaired entry");
    }
}

#[allow(dead_code)]
#[contractclient(name = "InventoryClient")]
trait Inventory {
    fn bundle(e: Env, left: u32, right: u32) -> (Val, Val);
    fn slot(e: Env, raw: Val, index: u32) -> (bool, Option<u32>);
    fn entry(e: Env, raw: Val, key: u32) -> (bool, Option<u32>);
    fn pick(e: Env, requests: Val, tiers: Val, index: u32, required: bool) -> Option<u32>;
    fn scan(e: Env, raw: Val, tiers: Val, strict: bool) -> (u32, u32, u32);
    fn manifest(e: Env, units: u32) -> (Val, Val, Val, Val, Val);
    fn availability(e: Env, raw: Val, index: u32) -> (bool, bool, Option<u32>);
    fn allocation(e: Env, raw: Val, key: u32) -> (bool, Option<u32>, Option<u32>);
    fn lot(e: Env, raw: Val, index: u32) -> (bool, Option<(u32, u32)>);
    fn layers(e: Env, pallets: Val, zones: Val, total: bool) -> (bool, bool, Option<u32>);
}

#[test]
fn scan_accepts_empty_and_full_containers_and_rejects_the_next_item() {
    use soroban_sdk::{Map, Vec};
    for (compiler, wasm) in super::emitted_guests(SOURCE) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let id = e.register(wasm.as_slice(), ());
        let stock = InventoryClient::new(&e, &id);
        let mut row = Vec::<u32>::new(&e);
        let mut bins = Map::<u32, u32>::new(&e);
        let (empty_row, empty_bins) = (row.to_val(), bins.to_val());
        for key in 0..64 {
            row.push_back(1);
            bins.set(key, 2);
        }
        let (full_row, full_bins) = (row.to_val(), bins.to_val());
        row.push_back(1);
        bins.set(64, 2);
        for strict in [false, true] {
            for (items, tiers, expected) in [
                (empty_row, empty_bins, (0, 0, 0)),
                (full_row, empty_bins, (64, 0, 0)),
                (empty_row, full_bins, (0, 128, 0)),
                (full_row, full_bins, (64, 128, 0)),
            ] {
                assert_eq!(stock.scan(&items, &tiers, &strict), expected, "{compiler}");
            }
            assert!(stock.try_scan(&row.to_val(), &empty_bins, &strict).is_err());
            assert!(stock.try_scan(&empty_row, &bins.to_val(), &strict).is_err());
            assert!(stock.try_scan(&empty_bins, &empty_row, &strict).is_err());
        }
    }
}

#[test]
fn private_members_are_encoded_once_and_checked_only_when_consumed() {
    use soroban_sdk::{map, vec};

    for (compiler, wasm) in super::emitted_guests(SOURCE) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let id = e.register(wasm.as_slice(), ());
        let stock = InventoryClient::new(&e, &id);
        let ticket = || e.as_contract(&id, || e.storage().instance().get::<_, u32>(&2u32));
        let (row, bins) = stock.bundle(&1, &2);
        assert_eq!(
            row.to_xdr(&e),
            vec![&e, 1u32, 2, 1, 2].to_xdr(&e),
            "{compiler} vec wire"
        );
        assert_eq!(
            bins.to_xdr(&e),
            map![&e, (1u32, 1u32), (2, 2)].to_xdr(&e),
            "{compiler} map wire"
        );
        assert!(stock.try_bundle(&10_001, &2).is_err());
        assert!(stock.try_bundle(&1, &10_001).is_err());
        assert_eq!(stock.slot(&row, &3), (true, Some(2)));
        assert_eq!(stock.entry(&bins, &1), (true, Some(1)));
        assert_eq!(stock.slot(&row, &4), (true, None));
        assert_eq!(stock.entry(&bins, &3), (true, None));
        assert!(
            stock.try_entry(&bins, &10_001).is_err(),
            "{compiler} bad key"
        );
        assert!(stock.try_slot(&bins, &0).is_err());
        assert!(stock.try_entry(&row, &1).is_err());
        for strict in [false, true] {
            assert_eq!(stock.scan(&row, &bins, &strict), (6, 3, 0));
            assert_eq!(stock.pick(&row, &bins, &1, &strict), Some(2));
        }
        let absent = vec![&e, 3u32].to_val();
        assert_eq!(stock.pick(&absent, &bins, &0, &false), None);
        assert!(stock.try_pick(&absent, &bins, &0, &true).is_err());
        assert_eq!(stock.pick(&row, &bins, &4, &false), None);
        assert!(stock.try_pick(&row, &bins, &5, &true).is_err());
        assert_eq!(ticket(), Some(4));

        let one: Val = 1u32.into_val(&e);
        let two: Val = 2u32.into_val(&e);
        let outside: Val = 10_001u32.into_val(&e);
        for bad in [1i32.into_val(&e), Val::VOID.to_val(), outside] {
            let old = vec![&e, one, bad, two].to_val();
            let tiers = map![&e, (one, one), (two, bad), (outside, two)].to_val();
            assert_eq!(stock.slot(&old, &1), (false, None));
            assert_eq!(stock.entry(&tiers, &2), (false, None));
            assert_eq!(stock.slot(&old, &2), (true, Some(2)));
            assert_eq!(stock.entry(&tiers, &1), (true, Some(1)));
            assert_eq!(stock.scan(&old, &tiers, &false), (3, 1, 3));
            assert!(stock.try_scan(&old, &bins, &true).is_err());
            assert!(stock.try_scan(&row, &tiers, &true).is_err());
            for required in [false, true] {
                assert!(stock.try_pick(&old, &bins, &1, &required).is_err());
                assert!(stock.try_pick(&row, &tiers, &1, &required).is_err());
                assert_eq!(ticket(), Some(4), "{compiler} decoder rollback");
            }
        }
        assert_eq!(stock.pick(&row, &bins, &0, &true), Some(1));
        assert_eq!(ticket(), Some(0), "{compiler} valid retry");
    }
}

#[test]
fn nested_inventory_retains_sentinels_and_checks_only_requested_layers() {
    use soroban_sdk::{map, vec, xdr::ScErrorCode, Error, Map, Vec};
    for (compiler, wasm) in super::emitted_guests(SOURCE) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let id = e.register(wasm.as_slice(), ());
        let stock = InventoryClient::new(&e, &id);
        let (slots, decisions, lots, pallets, zones) = stock.manifest(&9);
        let nine: Val = 9u32.into_val(&e);
        let unavailable = Error::from_contract_error(7).to_val();
        let expected = [
            vec![&e, nine, Val::VOID.to_val()].to_val(),
            map![&e, (1u32, nine), (2u32, unavailable)].to_val(),
            vec![&e, (9u32, 42u32)].to_val(),
            vec![&e, vec![&e, 9u32]].to_val(),
            map![&e, (3u32, map![&e, (1u32, 9u32)])].to_val(),
        ];
        for (actual, raw) in [slots, decisions, lots, pallets, zones]
            .into_iter()
            .zip(expected)
        {
            assert_eq!(actual.to_xdr(&e), raw.to_xdr(&e), "{compiler} manifest");
        }
        assert!(stock.try_manifest(&10_001).is_err());
        assert_eq!(stock.availability(&slots, &0), (true, true, Some(9)));
        assert_eq!(stock.availability(&slots, &1), (true, true, None));
        assert_eq!(stock.availability(&slots, &2), (true, false, None));
        assert_eq!(stock.allocation(&decisions, &1), (true, Some(9), None));
        assert_eq!(stock.allocation(&decisions, &2), (true, None, Some(7)));
        assert_eq!(stock.allocation(&decisions, &3), (true, None, None));
        let unknown = map![&e, (1u32, Error::from_contract_error(8).to_val())].to_val();
        assert_eq!(stock.allocation(&unknown, &1), (false, None, Some(8)));
        assert_eq!(stock.lot(&lots, &0), (true, Some((9, 42))));
        assert_eq!(stock.lot(&lots, &1), (true, None));
        let short = vec![&e, (9u32,)].to_val();
        assert!(stock.try_lot(&short, &0).is_err(), "{compiler} tuple arity");
        assert_eq!(stock.lot(&short, &1), (true, None));
        let missing = Vec::<Val>::new(&e).to_val();
        let empty = Map::<u32, Val>::new(&e).to_val();
        assert_eq!(stock.layers(&missing, &empty, &false), (false, false, None));
        assert_eq!(
            stock.layers(&slots, &decisions, &false),
            (false, false, None)
        );
        assert_eq!(
            stock.layers(&pallets, &zones, &true),
            (true, true, Some(18))
        );
        let invalid: [Val; 2] = [9i32.into_val(&e), 10_001u32.into_val(&e)];
        for bad in invalid {
            let row = vec![&e, bad].to_val();
            assert_eq!(stock.availability(&row, &0), (false, true, None));
            let result = map![&e, (1u32, bad)].to_val();
            assert_eq!(
                stock.allocation(&result, &1),
                (false, None, Some(ScErrorCode::UnexpectedType as u32))
            );
            let wrong = vec![&e, (bad, 42u32)].to_val();
            assert_eq!(stock.lot(&wrong, &0), (false, None));
            assert_eq!(stock.lot(&row, &0), (false, None));
            let old_rows = vec![&e, row].to_val();
            let old_zones = map![&e, (3u32, result)].to_val();
            assert_eq!(
                stock.layers(&old_rows, &old_zones, &false),
                (true, true, None)
            );
            assert!(stock.try_layers(&old_rows, &zones, &true).is_err());
            assert!(stock.try_layers(&pallets, &old_zones, &true).is_err());
        }
        let wrong_id = vec![&e, (9u32, 42i32)].to_val();
        assert_eq!(stock.lot(&wrong_id, &0), (false, None));
        let wrong_object = map![&e, (3u32, nine)].to_val();
        assert_eq!(
            stock.layers(&pallets, &wrong_object, &false),
            (true, false, None)
        );
    }
}
