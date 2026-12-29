use soroban_sdk::{contract, contractimpl, xdr::ScErrorType, Env, FromVal, IntoVal, Map, Val, Vec};

type Word = [u8; 4];

#[contract]
pub struct ByteWords;

#[contractimpl]
impl ByteWords {
    pub fn make(e: Env, n: u32) -> (u32, u32, u32, u32) {
        let key = n.to_be_bytes();
        let words = [key, [0u8, 0, 0, 7]];
        let mut items = Vec::from_array(&e, words);
        items.push_back(n.wrapping_add(1).to_be_bytes());
        let first = items.try_get(0).unwrap().unwrap();
        let last = items.try_pop_back().unwrap().unwrap();
        let mut pairs = Map::from_array(&e, [(key, first)]);
        pairs.set(key, last);
        let result = pairs.try_get(key).unwrap().unwrap();
        (
            u32::from_be_bytes(first),
            u32::from_be_bytes(result),
            items.len(),
            pairs.len(),
        )
    }

    pub fn export(e: Env, n: u32) -> Val {
        let items = Vec::<Word>::from_array(&e, [n.to_be_bytes(), [0u8; 4]]);
        items.to_val()
    }

    // Try identical conversions before and during a destructive read.
    pub fn take(e: Env, raw: Val) -> (u32, u32, u32) {
        let mut items = Vec::<Word>::from_val(&e, &raw);
        let read = match items.try_get(0) {
            Ok(Some(word)) => u32::from_be_bytes(word),
            Ok(None) => 0,
            Err(err) if err.is_type(ScErrorType::Value) => err.get_code(),
            Err(_) => 99,
        };
        let pop = match items.try_pop_front() {
            Ok(Some(word)) => u32::from_be_bytes(word),
            Ok(None) => 0,
            Err(err) => err.get_code(),
        };
        (read, pop, items.len())
    }

    pub fn first(e: Env, raw: Val) -> u32 {
        let items = Vec::<Word>::from_val(&e, &raw);
        u32::from_be_bytes(items.first().unwrap())
    }

    pub fn nested(e: Env, raw: Val) -> (u32, u32) {
        let mut items = Vec::<Option<Word>>::from_val(&e, &raw);
        let status = match items.try_pop_front() {
            Ok(None) => 0,
            Ok(Some(None)) => 1,
            Ok(Some(Some(word))) => u32::from_be_bytes(word),
            Err(err) => err.get_code(),
        };
        (status, items.len())
    }

    pub fn lookup(e: Env, raw: Val, key: u32) -> u32 {
        let pairs = Map::<Word, Word>::from_val(&e, &raw);
        match pairs.try_get(key.to_be_bytes()) {
            Ok(Some(word)) => u32::from_be_bytes(word),
            Ok(None) => 0,
            Err(err) => err.get_code(),
        }
    }

    pub fn rows(e: Env, n: u32) -> Val {
        let head = n.to_be_bytes();
        let tails = (Some(head), n);
        let mut rows = Vec::from_array(&e, [(head, tails)]);
        rows.push_back(([0u8; 4], (None, 0)));
        let first = rows.first().unwrap();
        let mut journal = Map::<(Word, u32), (Word, (Option<Word>, u32))>::new(&e);
        journal.set((head, n), first);
        journal.get((head, n)).unwrap().into_val(&e)
    }

    pub fn row(e: Env, raw: Val) -> (u32, u32, u32) {
        let mut rows = Vec::<(Word, (Option<Word>, u32))>::from_val(&e, &raw);
        let status = match rows.try_get(0) {
            Ok(Some((id, (next, n)))) => {
                u32::from_be_bytes(id) ^ n ^ u32::from_be_bytes(next.unwrap_or([0u8; 4]))
            }
            Ok(None) => 0,
            Err(err) => err.get_code(),
        };
        let taken = match rows.try_pop_back() {
            Ok(Some((id, _))) => u32::from_be_bytes(id),
            Ok(None) => 0,
            Err(err) => err.get_code(),
        };
        (status, taken, rows.len())
    }

    pub fn visit(e: Env, raw: Val) -> u32 {
        let items = Vec::<Word>::from_val(&e, &raw);
        let mut it = items.try_iter();
        match it.next() {
            Some(Ok(word)) => u32::from_be_bytes(word),
            Some(Err(err)) => err.get_code(),
            None => 0,
        }
    }
}
