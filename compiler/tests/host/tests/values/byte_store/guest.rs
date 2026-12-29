use soroban_sdk::{contract, contractimpl, BytesN, Env, Error, Val};

#[contract]
pub struct ByteStore;

#[contractimpl]
impl ByteStore {
    pub fn seed(e: Env) -> BytesN<4> {
        let p = e.storage().persistent();
        p.set(&1u32, &[1u8, 2, 3, 4]);
        p.get::<_, BytesN<4>>(&1u32).unwrap()
    }

    pub fn read(e: Env, key: BytesN<2>) -> Option<BytesN<4>> {
        let p = e.storage().persistent();
        let row: Option<[u8; 4]> = p.get(&key.to_array());
        row.map(|data| BytesN::from_array(&e, &data))
    }

    pub fn eager(e: Env, key: BytesN<2>) -> BytesN<4> {
        let p = e.storage().persistent();
        let row = p.get::<_, [u8; 4]>(&key).unwrap_or({
            p.set(&key.to_array(), &[9u8; 4]);
            [8u8; 4]
        });
        BytesN::from_array(&e, &row)
    }

    pub fn advance(e: Env, key: BytesN<2>) -> BytesN<4> {
        let p = e.storage().persistent();
        let row = p.update(&key, |old: Option<[u8; 4]>| {
            let mut data = old.unwrap_or([0u8; 4]);
            data[1] = data[1].wrapping_add(1);
            data
        });
        BytesN::from_array(&e, &row)
    }

    pub fn revise(e: Env, key: BytesN<2>, accept: bool) -> bool {
        let p = e.storage().persistent();
        let response = p.try_update::<_, [u8; 4], Error>(&key.to_array(), |old| {
            let mut data = old.unwrap_or([0u8; 4]);
            data[2] = data[2].wrapping_add(1);
            e.storage().instance().set(&9u32, &data);
            if accept {
                Ok(data)
            } else {
                Err(Error::from_contract_error(7))
            }
        });
        response.is_ok()
    }

    pub fn replace(e: Env, key: BytesN<2>, raw: Val) -> bool {
        let p = e.storage().persistent();
        e.storage().instance().set(&9u32, &[255u8; 4]);
        p.set(&key, &raw);
        p.get::<_, [u8; 4]>(&key.to_array()).is_some()
    }

    pub fn optional(e: Env) -> u32 {
        let value: Option<Option<[u8; 4]>> = e.storage().temporary().get(&7u32);
        match value {
            None => 0,
            Some(None) => 1,
            Some(Some(bytes)) => 2 + (bytes[0] as u32),
        }
    }

    pub fn stage(e: Env, value: Option<BytesN<4>>) -> bool {
        let p = e.storage().temporary();
        let local = value.map(|row| row.to_array());
        p.set(&7u32, &local);
        p.get::<_, Option<BytesN<4>>>(&7u32).unwrap().is_some()
    }

    pub fn cycle(e: Env) -> bool {
        let p = e.storage().temporary();
        let next = p.update::<_, Option<[u8; 4]>>(&7u32, |old| match old {
            None => None,
            Some(None) => Some([5u8, 6, 7, 8]),
            Some(Some(_)) => None,
        });
        next.is_some()
    }

    pub fn revise_optional(e: Env, accept: bool) -> bool {
        let p = e.storage().temporary();
        let changed = p.try_update::<_, Option<[u8; 4]>, Error>(&7u32, |old| {
            if accept {
                if old.is_some_and(|row| row.is_some()) {
                    Ok(None)
                } else {
                    Ok(Some([8u8; 4]))
                }
            } else {
                Err(Error::from_contract_error(8))
            }
        });
        changed.is_ok()
    }

    pub fn replace_optional(e: Env, raw: Val) -> bool {
        let p = e.storage().temporary();
        p.set(&7u32, &raw);
        p.get::<_, Option<[u8; 4]>>(&7u32).unwrap().is_some()
    }
}
