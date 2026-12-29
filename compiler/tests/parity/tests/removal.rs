//! The SDK returns a unit option. Saving it cannot lose the discriminator.
use super::Pair;
use soroban_sdk::{map, symbol_short, Bytes, IntoVal, Map, Val, Vec};

#[test]
fn presence_outlives_the_update() {
    let p = Pair::new("removal");
    let e = p.env();
    for n in 0..=3usize {
        for index in [0u32, 1, 2, 3, u32::MAX] {
            let mut data = vec![1u8, 2, 3];
            data.truncate(n);
            let bytes = Bytes::from_slice(e, &data);
            let items = Vec::from_slice(
                e,
                &data
                    .iter()
                    .copied()
                    .map(u32::from)
                    .collect::<std::vec::Vec<_>>(),
            );
            let present = (index as usize) < n;
            if present {
                data.remove(index as usize);
            }
            let ids = Vec::from_slice(
                e,
                &data
                    .iter()
                    .copied()
                    .map(u32::from)
                    .collect::<std::vec::Vec<_>>(),
            );
            p.returns(
                "withdraw",
                (items, index),
                (ids, present, data.len() as u32),
            );
            p.returns(
                "shift",
                (bytes, index),
                (Bytes::from_slice(e, &data), !present, data.len() as u32),
            );
        }
    }
}

#[test]
fn map_returns_the_count_only_on_a_hit() {
    let p = Pair::new("removal");
    let e = p.env();
    for key in [0u32, 1, 2, u32::MAX] {
        let items = map![e, (1u32, 0i32), (u32::MAX, -7)];
        let mut after = items.clone();
        let present = after.remove(key).is_some();
        let count = present.then_some(after.len());
        p.returns("clear", (items, key), (after, count));
    }
}

#[test]
fn two_fields_keep_their_independent_update_results() {
    let p = Pair::new("removal");
    let e = p.env();
    for index in [0u32, 1, 2, 3, u32::MAX] {
        let mut ids = vec![25u32, 9];
        let mut flags = vec![1u8, 2, 3];
        if index < 2 {
            ids.remove(index as usize);
        }
        if index < 3 {
            flags.remove(index as usize);
        }
        let after: Map<_, Val> = map![
            e,
            (
                symbol_short!("flags"),
                Bytes::from_slice(e, &flags).into_val(e)
            ),
            (symbol_short!("ids"), Vec::from_slice(e, &ids).into_val(e))
        ];
        p.returns("erase", (25u32, index), (after, index < 2, index < 3));
    }
}
#[test]
fn computed_price_entries_keep_the_last_update() {
    let p = Pair::new("removal");
    let e = p.env();
    for id in [0u32, 3, 4, u32::MAX] {
        for cost in [i32::MIN, 0, i32::MAX] {
            let mut prices = map![e, (3u32, 2i32)];
            prices.set(id, cost);
            prices.set(4u32, 9);
            p.returns("prices", (id, cost), prices);
        }
    }
}
