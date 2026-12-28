use soroban_sdk::{contract, contractimpl, map, vec, Env, Map, Vec};

#[contract]
pub struct Bins;

#[contractimpl]
impl Bins {
    pub fn receive(e: Env, id: u32, units: i64) -> (u32, i64, u32, u32) {
        let mut ids = Vec::new(&e);
        let mut amounts = map![&e];
        let mut step = 0u32;
        let before = ids.len();
        ids.push_back({
            step += 1;
            id
        });
        amounts.set(
            {
                step = step * 10 + 2;
                id
            },
            {
                step = step * 10 + 3;
                units
            },
        );
        (
            ids.get(before).unwrap(),
            amounts.get(id).unwrap(),
            step,
            amounts.len(),
        )
    }

    pub fn restock(e: Env, id: u32, units: i64) -> (u32, i64, u32, i64) {
        let mut ids = Vec::from_array(&e, []);
        let mut incoming = Map::from_array(&e, []);
        let mut scanned = Vec::from_slice(&e, &[]);
        let mut changes = Vec::from_iter(&e, []);
        ids.push_back(id);
        incoming.set(id, units);
        scanned.extend_from_array([id]);
        changes.push_front(units);
        (
            ids.first_unchecked(),
            incoming.get(id).unwrap(),
            scanned.len(),
            changes.last_unchecked(),
        )
    }

    pub fn batches(e: Env, id: u32, units: i64) -> (u32, i64, u32, i64) {
        let mut index = Map::new(&e);
        index.set(id, units);
        let mut ids = vec![&e];
        ids.push_front(id);
        let mut quantities = Vec::new(&e);
        quantities.extend_from_slice(&[units, 10i64]);
        let mut copy = Vec::new(&e);
        copy.append(&quantities);
        let mut quantities = Vec::new(&e);
        quantities.insert(0, id);
        quantities.extend([7u32, 8]);
        (
            ids.first_unchecked(),
            index.get(id).unwrap(),
            quantities.len(),
            copy.last_unchecked(),
        )
    }
}
