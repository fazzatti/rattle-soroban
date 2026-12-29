#![no_std]

// A handle is relative to a single guest call. Return the distances
// to two other object allocations within that same call.
use soroban_sdk::{
    contract, contractimpl, xdr::ScErrorType, Bytes, BytesN, Env, FromVal, Map, Val, Vec,
};

// The caller observes guest handle identity, not the helper itself.
fn snapshot(e: &Env, page: &[u8]) -> Bytes {
    Bytes::from_slice(e, page)
}

// The ignored arguments allocate objects too. Forwarding the copy
// must keep those evaluations on either side of the borrowed row.
fn surrounded(e: &Env, _prefix: Bytes, page: &[u8], _suffix: Bytes) -> Bytes {
    Bytes::from_slice(e, page)
}

#[contract]
pub struct Order;

#[contractimpl]
impl Order {
    // Inference on a private byte array must keep the native u8 width.
    // None of these locals has an explicit type or a narrowing cast.
    pub fn octets(b: Bytes, fixed: BytesN<4>) -> (u32, u32, u32, u32, u32) {
        let direct = [
            b.first_unchecked(),
            b.get_unchecked(1),
            fixed.get_unchecked(2),
            fixed.last_unchecked(),
        ];
        let checked = [
            fixed.first().unwrap(),
            fixed.get(1).unwrap(),
            b.get(2).unwrap(),
            b.last().unwrap(),
        ];
        let edge = [
            fixed.first_unchecked(),
            b.last_unchecked(),
            fixed.last().unwrap(),
            b.first().unwrap(),
        ];
        let popped = {
            let mut v = b;
            let last = v.pop_back().unwrap();
            let previous = v.pop_back_unchecked();
            [last, previous, v.last_unchecked(), v.first_unchecked()]
        };
        let first = fixed.iter().next().unwrap();
        (
            u32::from_be_bytes(direct),
            u32::from_le_bytes(checked),
            u32::from_be_bytes(edge),
            u32::from_be_bytes(popped),
            first.wrapping_add(1) as u32,
        )
    }

    // Each shift discards high bits before the SDK widens the byte to
    // the host's U32Val. Keep both directions of a live byte cursor.
    pub fn edits(input: Bytes, row: BytesN<4>) -> (Bytes, BytesN<4>) {
        let mut it = input.iter();
        let first = it.next().unwrap();
        let last = it.next_back().unwrap();
        let tail = row.clone().into_iter().next_back().unwrap();
        let mut b = input;
        let mut fixed = row;
        b.push_back(first << 1);
        b.set(1, !(last << 1));
        b.insert(0, (fixed.first().unwrap() << 2) | 3);
        fixed.set(2, (b.get(2).unwrap() << 3) ^ 0x5a);
        b.push_back(tail << 3);
        (b, fixed)
    }

    pub fn byte_rows(e: Env, n: u32) -> (bool, bool, Bytes, Bytes, u64, u64, u64) {
        let row = [7u8, 9, 17, 33];
        let a = Bytes::from_array(&e, &row);
        let b = Bytes::from_slice(&e, &row);
        let c = BytesN::<4>::from_array(&e, &row);
        let separate = !a.to_val().shallow_eq(&b.to_val())
            && !b.to_val().shallow_eq(&c.to_val())
            && !a.to_val().shallow_eq(&c.to_val());
        let page = &row[1..n as usize];
        let left = snapshot(&e, page);
        let mut right = snapshot(&e, page);
        let initial = right.to_val();
        let independent = !left.to_val().shallow_eq(&initial);
        right.extend_from_slice(b"ab");
        let first = right.to_val().get_payload();
        right.extend_from_array(&[0, 255]);
        let second = right.to_val().get_payload();
        right.extend_from_slice(&[]);
        let last = right.to_val().get_payload();
        (
            separate,
            independent,
            left,
            right,
            first - initial.get_payload(),
            second - first,
            last - second,
        )
    }

    pub fn construct(e: Env, n: u32) -> (u64, u64, u64, u64, bool, u64, u64) {
        let first = Vec::<u32>::new(&e).to_val().get_payload();
        // Rust does not allocate a Soroban object for this local array.
        let row = [n, 11];
        let a = Vec::from_array(&e, row).to_val().get_payload();
        let b = Vec::from_array(&e, row).to_val().get_payload();
        let c = Vec::from_slice(&e, &row).to_val().get_payload();
        let mut copied = Vec::from_iter(&e, row);
        let d = copied.to_val();
        copied.extend([]);
        copied.extend([n; 0]);
        let unchanged = d.shallow_eq(&copied.to_val());
        copied.extend_from_array([]);
        let after = copied.to_val().get_payload();
        // The second initializer runs before from_slice allocates its
        // empty destination, and before it inserts the first element.
        let trace = Vec::from_slice(
            &e,
            &[0u64, Vec::<u32>::new(&e).to_val().get_payload() - after],
        );
        (
            a - first,
            b - a,
            c - b,
            d.get_payload() - c,
            unchanged,
            after - d.get_payload(),
            trace.last_unchecked(),
        )
    }

    pub fn captures(e: Env, n: u32) -> (u64, u64, u64, u64, Bytes, Bytes, Bytes, u32) {
        let start = Bytes::new(&e).to_val().get_payload();
        let mut reads = 0u32;
        let row = [
            {
                reads += 1;
                n as u8
            },
            {
                reads += 1;
                reads as u8
            },
        ];
        let first = Bytes::from_array(&e, &row);
        let a = first.to_val().get_payload();
        let second = snapshot(&e, &row);
        let b = second.to_val().get_payload();
        let tag = [9u8; 3];
        let c = snapshot(&e, &tag).to_val().get_payload();
        let third = surrounded(&e, Bytes::new(&e), &row, {
            reads += 1;
            Bytes::new(&e)
        });
        let d = third.to_val().get_payload();
        (a - start, b - a, c - b, d - c, first, second, third, reads)
    }

    pub fn extension(e: Env, n: u32) -> (bool, bool, u64, u32, u32) {
        let source = [7u32, 9, 31];
        let mut ids = Vec::<u32>::new(&e);
        let first = ids.to_val();
        ids.extend_from_slice(&[]);
        let empty = first.shallow_eq(&ids.to_val());
        ids.extend_from_slice(&source);
        ids.extend_from_slice(&[42u32, 51]);
        let saved = ids.to_val();
        let distance = saved.get_payload() - first.get_payload();
        let page = &source[..n as usize];
        ids.extend_from_slice(page);
        (
            empty,
            saved.shallow_eq(&ids.to_val()),
            distance,
            ids.len(),
            ids.last().unwrap(),
        )
    }

    pub fn bytes(e: Env, key: u32) -> (u64, u64) {
        let first = Bytes::new(&e).to_val().get_payload();
        let item = e
            .storage()
            .persistent()
            .get::<_, Bytes>(&key)
            .unwrap_or(Bytes::new(&e));
        let selected = item.to_val().get_payload();
        let last = Bytes::new(&e).to_val().get_payload();
        (selected - first, last - first)
    }

    pub fn data(e: Env, key: u32) -> (u64, u64) {
        let first = Bytes::new(&e).to_val().get_payload();
        let item = e
            .storage()
            .persistent()
            .get::<_, Bytes>(&key)
            .unwrap_or(Bytes::from_slice(&e, b"new"));
        let selected = item.to_val().get_payload();
        let last = Bytes::new(&e).to_val().get_payload();
        (selected - first, last - first)
    }

    // Accessing page 7 must work even if page 1 or one of its cells
    // has the wrong type. The two lookups have different error types.
    pub fn pages(e: Env, raw: Val, index: u32) -> (u32, u32, u32) {
        let mut pages = Map::<u32, Vec<[u8; 4]>>::from_val(&e, &raw);
        let known = Vec::<[u8; 4]>::from_array(&e, [[1u8, 2, 3, 4]]);
        pages.set(7, known);
        e.storage().instance().set(&77u64, &pages);
        let saved: Map<u32, Vec<[u8; 4]>> = e.storage().instance().get(&77u64).unwrap();
        let word = u32::from_be_bytes(saved.get_unchecked(7).get_unchecked(0));
        match saved.try_get(1) {
            Ok(None) => (word, 0, 0),
            Err(_) => (word, 1, 0),
            Ok(Some(row)) => match row.try_get(index) {
                Ok(None) => (word, 2, 0),
                Err(err) if err.is_type(ScErrorType::Value) => (word, 3, err.get_code()),
                Err(_) => (word, 4, 0),
                Ok(Some(cell)) => (word, 5, u32::from_be_bytes(cell)),
            },
        }
    }

    pub fn vector(e: Env, key: u32) -> (u64, u64) {
        let first = Bytes::new(&e).to_val().get_payload();
        let item = e
            .storage()
            .instance()
            .get::<_, Vec<u32>>(&key)
            .unwrap_or(Vec::new(&e));
        let selected = item.to_val().get_payload();
        let last = Bytes::new(&e).to_val().get_payload();
        (selected - first, last - first)
    }

    pub fn map(e: Env, key: u32) -> (u64, u64) {
        let first = Bytes::new(&e).to_val().get_payload();
        let item = e
            .storage()
            .temporary()
            .get::<_, Map<u32, u32>>(&key)
            .unwrap_or(Map::new(&e));
        let selected = item.to_val().get_payload();
        let last = Bytes::new(&e).to_val().get_payload();
        (selected - first, last - first)
    }
}
