use soroban_sdk::{contract, contractimpl, map, vec, Env, Error, IntoVal, Map, Val, Vec};

#[contract]
pub struct WireProbe;

fn through_tuple(pair: (Option<Val>, u32)) -> (Option<Val>, u32) {
    pair
}

fn through_array(items: [Option<Val>; 2]) -> [Option<Val>; 2] {
    items
}

#[contractimpl]
impl WireProbe {
    pub fn local(e: Env, raw: Val) -> (bool, bool, bool, Val) {
        let pair = through_tuple((Some(raw), 1));
        let data: [Option<Val>; 2] = [pair.0, None];
        let items = through_array(data);
        let view: &[Option<Val>] = &items;
        let from_slice = view[0].is_some();
        let sdk = Vec::from_array(&e, items);
        (
            pair.0.is_some(),
            from_slice,
            sdk.get_unchecked(0).is_none(),
            sdk.to_val(),
        )
    }

    pub fn encode(e: Env, raw: Val) -> (Val, Val, Val, Val, bool) {
        let item: Option<Val> = Some(raw);
        let inferred = vec![&e, item];
        let entries = map![&e, (1u32, item)];
        let records = vec![&e, (item,)];
        let explicit: Vec<Option<Val>> = vec![&e, item];
        (
            inferred.to_vals().to_val(),
            entries.values().to_vals().to_val(),
            records.to_vals().to_val(),
            explicit.to_val(),
            inferred.get_unchecked(0).is_none(),
        )
    }

    pub fn roundtrip(e: Env, raw: Val) -> (Val, Val) {
        let nested = ((Some(raw),), 5u32);
        let instance = e.storage().instance();
        instance.set(&17u32, &nested);
        let data: Val = instance.get(&17u32).unwrap();
        (nested.into_val(&e), data)
    }

    pub fn updates(e: Env, raw: Val) -> (Val, Val, Val, Val, u32) {
        let item: Option<Val> = Some(raw);
        let items = [item];
        let mut v = Vec::from_array(&e, items);
        v.push_back(item);
        let rows = [(3u32, item), (9u32, None)];
        let mut m = Map::from_array(&e, rows);
        m.set(9, item);
        let keyed = map![&e, (item, 3u32), (None, 4u32)];
        let reply: Result<Val, Error> = Ok(raw);
        let replies = vec![&e, reply];
        let state = e.storage().instance();
        state.set(&13u32, &v);
        let saved: Vec<Option<Val>> = state.get(&13u32).unwrap();
        (
            saved.to_val(),
            m.to_val(),
            keyed.to_val(),
            replies.to_val(),
            v.len(),
        )
    }
}
