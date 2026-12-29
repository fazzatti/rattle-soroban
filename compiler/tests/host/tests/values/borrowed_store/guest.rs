use soroban_sdk::{contract, contractimpl, Bytes, BytesN, Env, Error, String, Val};

#[contract]
pub struct BorrowedStore;

#[contractimpl]
impl BorrowedStore {
    pub fn save(e: Env, input: BytesN<5>, end: u32, second: bool) -> u32 {
        let titles = ["é", "xy"];
        let slot = usize::from(second);
        e.storage().instance().set::<_, &str>(&1u32, &titles[slot]);
        let data = input.to_array();
        let mut order = 0u32;
        let rows = [&data[1..end as usize], &data[..0]];
        let row = usize::from(end == 1);
        e.storage().temporary().set::<_, &[u8]>(&2u32, &rows[row]);
        let p = e.storage().persistent();
        p.set::<u32, (&str, (&[u8], u32))>(
            &{
                order += 1;
                3
            },
            &(
                titles[slot],
                (rows[row], {
                    order = order * 10 + 2;
                    17
                }),
            ),
        );
        order
    }

    pub fn read(e: Env) -> (String, Bytes, u32) {
        let title: String = e.storage().instance().get(&1u32).unwrap();
        let payload: Bytes = e.storage().temporary().get(&2u32).unwrap();
        let p = e.storage().persistent();
        let (name, (bytes, revision)) = p.get::<_, (String, (Bytes, u32))>(&3u32).unwrap();
        assert!(title == name && payload == bytes);
        (title, payload, revision)
    }

    pub fn mistake(e: Env) -> bool {
        let i = e.storage().instance();
        i.set(&1u32, &"discard");
        let data: &[u8] = b"discard";
        e.storage().temporary().set::<_, &[u8]>(&2u32, &data);
        i.get::<_, Bytes>(&1u32).is_some()
    }

    pub fn stage(e: Env, mode: u32) -> (u32, u32) {
        let i = e.storage().instance();
        let t = e.storage().temporary();
        if mode == 1 {
            i.set::<_, Option<&str>>(&1u32, &None);
            t.set::<_, Option<&[u8]>>(&2u32, &None);
        } else if mode == 2 {
            i.set(&1u32, &Some(""));
            let empty: &[u8] = b"";
            t.set(&2u32, &Some(empty));
        } else if mode == 3 {
            i.set::<_, Option<&str>>(&1u32, &Some("é"));
            let data = [0u8, 195, 169, 255];
            let saved = Some(&data[1..3]);
            t.set::<_, Option<&[u8]>>(&2u32, &saved);
        }
        let text = match i.get::<_, Option<String>>(&1u32) {
            None => 0u32,
            Some(None) => 1,
            Some(Some(s)) => 2u32 + s.len(),
        };
        let payload = match t.get::<_, Option<Bytes>>(&2u32) {
            None => 0u32,
            Some(None) => 1,
            Some(Some(b)) => 2u32 + b.len(),
        };
        (text, payload)
    }

    pub fn packet(e: Env, input: BytesN<4>, accept: bool) -> (BytesN<4>, u32) {
        let p = e.storage().persistent();
        p.set(&3u32, &(input.to_array(), 7u32));
        let r = p.try_update::<_, ([u8; 4], u32), Error>(&3u32, |old| {
            let (mut data, n) = old.unwrap();
            data[1] = data[1].wrapping_add(1);
            if accept {
                Ok((data, n + 1))
            } else {
                Err(Error::from_contract_error(7))
            }
        });
        assert!(r.is_ok() == accept);
        let (row, revision) = p.get::<_, ([u8; 4], u32)>(&3u32).unwrap();
        (BytesN::from_array(&e, &row), revision)
    }

    pub fn replace(e: Env, raw: Val) -> bool {
        e.storage().instance().set(&1u32, &Some("discard"));
        let p = e.storage().persistent();
        p.set(&3u32, &raw);
        p.get::<_, ([u8; 4], u32)>(&3u32).is_some()
    }
}
