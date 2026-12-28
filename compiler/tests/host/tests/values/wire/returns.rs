use soroban_sdk::{contract, contracterror, contractimpl, map, vec, Env, Error, Val, Vec};

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Refusal {
    Denied = 7,
}

type Entry = Option<Result<Val, Error>>;
type Reply = Result<Option<Val>, Error>;

fn relay(item: Entry) -> Entry {
    item
}

fn deliver(item: &Reply) -> Reply {
    *item
}

#[contract]
pub struct Returns;

#[contractimpl]
impl Returns {
    pub fn observe(e: Env, raw: Val) -> (bool, bool, bool, bool, bool, bool, bool, bool) {
        let entry: Entry = Some(Ok(raw));
        let reply: Reply = Ok(Some(raw));
        let first = relay(entry);
        let last = deliver(&reply);
        let items = vec![&e, first];
        let entries = map![&e, (1u32, last)];
        let a: Option<Entry> = items.get(0);
        let b: Option<Reply> = entries.get(1);
        let missing_a: Option<Entry> = items.get(1);
        let missing_b: Option<Reply> = entries.get(2);
        let x = a.unwrap();
        let y = b.unwrap();
        (
            first.unwrap().is_ok(),
            last.unwrap().is_some(),
            x.is_none(),
            x.is_some() && x.unwrap().is_err(),
            y.is_err(),
            y.is_ok() && y.unwrap().is_none(),
            missing_a.is_none(),
            missing_b.is_none(),
        )
    }

    pub fn optional(e: Env, raw: Val, early: bool, mark: u32) -> Option<Result<Val, Refusal>> {
        let item: Option<Result<Val, Refusal>> = Some(Ok(raw));
        e.storage().instance().set(&1u32, &mark);
        if early {
            return item;
        }
        item
    }

    pub fn reply(e: Env, raw: Val, early: bool, mark: u32) -> Result<Option<Val>, Refusal> {
        let item: Result<Option<Val>, Refusal> = Ok(Some(raw));
        e.storage().instance().set(&1u32, &mark);
        if early {
            return item;
        }
        item
    }

    pub fn direct(e: Env, raw: Val, early: bool) -> (bool, bool, u32, u32) {
        let a = Self::optional(e.clone(), raw, early, 31);
        let first = Self::saved(e.clone());
        let b = Self::reply(e.clone(), raw, early, 47);
        let last = Self::saved(e);
        (
            a.is_some() && a.unwrap().is_ok(),
            b.is_ok() && b.unwrap().is_some(),
            first,
            last,
        )
    }

    pub fn maybe(raw: Val) -> Option<Val> {
        Some(raw)
    }

    pub fn outcome(raw: Val) -> Result<Val, Refusal> {
        Ok(raw)
    }

    pub fn classify(item: Option<Val>, reply: Result<Val, Refusal>) -> (bool, bool) {
        (item.is_some(), reply.is_ok())
    }

    pub fn ordinary(raw: Val) -> (bool, bool, bool, bool) {
        let item = Self::maybe(raw);
        let reply = Self::outcome(raw);
        let pair = Self::classify(item, reply);
        (item.is_some(), reply.is_ok(), pair.0, pair.1)
    }

    pub fn packed(raw: Val) -> (Option<Val>, Result<Val, Refusal>) {
        (Some(raw), Ok(raw))
    }

    pub fn consume(pair: (Option<Val>, Result<Val, Refusal>)) -> (bool, bool) {
        (pair.0.is_some(), pair.1.is_ok())
    }

    pub fn product(raw: Val) -> (bool, bool, bool, bool) {
        let pair = Self::packed(raw);
        let flags = Self::consume(pair);
        (pair.0.is_some(), pair.1.is_ok(), flags.0, flags.1)
    }

    pub fn seen(item: Option<Val>) -> bool {
        item.is_some()
    }

    pub fn callback(e: Env, raw: Val) -> (bool, bool, bool) {
        let row: Vec<Option<Val>> = vec![&e, Some(raw)];
        let hit = row.get(0).is_some_and(Self::seen);
        let miss = row.get(1).is_some_and(Self::seen);
        let local = [Some(raw)].map(Self::seen);
        (hit, miss, local[0])
    }

    pub fn saved(e: Env) -> u32 {
        e.storage().instance().get(&1u32).unwrap_or(0)
    }
}
