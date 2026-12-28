use soroban_sdk::{contract, contracterror, contractimpl, map, vec, Env, Error, Map, Val, Vec};

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Rejected {
    Denied = 7,
}

#[contract]
pub struct Sparse;

#[contractimpl]
impl Sparse {
    pub fn optional(e: Env, raw: Val) -> (Val, bool) {
        let values: Vec<Option<Result<Val, Error>>> = vec![&e, Some(Ok(raw))];
        (values.to_val(), values.get_unchecked(0).is_none())
    }

    pub fn reply(e: Env, raw: Val) -> (Val, bool) {
        let values: Vec<Result<Option<Val>, Error>> = vec![&e, Ok(Some(raw))];
        (values.to_val(), values.get_unchecked(0).is_err())
    }

    pub fn edits(e: Env, raw: Val) -> (Val, Val, Val, bool, bool, bool, bool, bool) {
        let item: Option<Result<Val, Error>> = Some(Ok(raw));
        let reply: Result<Option<Val>, Error> = Ok(Some(raw));
        let mut v = vec![&e, item];
        let earlier = v.get_unchecked(0);
        v.push_back(earlier);
        v.set(1, item);
        v.insert(0, Some(Ok(raw)));
        let mut m = map![&e, (item, reply)];
        let mut key = item;
        m.set(key, {
            key = None;
            reply
        });
        let inserted = m.to_val();
        let after = m.contains_key(key);
        let got = m.get_unchecked(item).is_err();
        let checked = m.try_get(item).unwrap().is_some();
        let removed = m.remove(item).is_some();
        (
            v.to_val(),
            inserted,
            m.to_val(),
            v.contains(item),
            after,
            got,
            checked,
            removed,
        )
    }

    pub fn lazy(e: Env, raw: Val) -> (Val, Val, u32, u32) {
        let first: Option<Result<Val, Rejected>> = Some(Ok(raw));
        let last: Result<Option<Val>, Rejected> = Ok(Some(raw));
        let items = [first];
        let left = Vec::from_array(&e, items);
        let rows = [(1u32, last)];
        let right = Map::from_array(&e, rows);
        let code = match left.try_get(0) {
            Err(reason) => reason.get_code(),
            Ok(_) => 0u32,
        };
        let other = match right.try_get(1) {
            Err(reason) => reason.get_code(),
            Ok(_) => 0u32,
        };
        (left.to_val(), right.to_val(), code, other)
    }

    pub fn push(
        items: Vec<Option<Result<Val, Error>>>,
        raw: Val,
    ) -> Vec<Option<Result<Val, Error>>> {
        let mut next = items;
        next.push_back(Some(Ok(raw)));
        next
    }

    pub fn put(
        entries: Map<u32, Result<Option<Val>, Error>>,
        raw: Val,
    ) -> Map<u32, Result<Option<Val>, Error>> {
        let mut next = entries;
        next.set(1, Ok(Some(raw)));
        next
    }
}
