#![no_std]

use soroban_sdk::{
    contract, contractargs, contractclient, contracterror, contractevent, contractimpl,
    contracttrait, contracttype,
    storage::{Instance, Storage},
    symbol_short,
    token::TokenArgs,
    Address, Env, Error, Event, Symbol, Val, Vec,
};

type Shelf = Instance;
type Desk<'a> = Reader<'a>;

#[contractargs(name = "ReaderArgs")]
#[contractclient(name = "Reader")]
pub trait Lookup {
    type Revision;
    const SCALE: u32 = 100;
    const VERSION: u32;
    fn read(e: Env, key: u32) -> u32;
}

fn read_shared(store: &Shelf, key: u32) -> u32 {
    store.get(&key).unwrap_or(0)
}

fn replace(store: Shelf, key: u32, units: u32) -> (u32, u32) {
    let before = read_shared(&store, key);
    store.set(&key, &units);
    (before, read_shared(&store, key))
}

fn inspect(root: Storage, key: u32) -> u32 {
    read_shared(&root.instance(), key)
}

fn lookup(client: &Reader<'_>, key: u32) -> u32 {
    let args = ReaderArgs::read(&key);
    client.read(args.0)
}

fn compare(mut client: Desk<'_>, next: Address, key: u32) -> (u32, u32) {
    let first = lookup(&client, key);
    client.address = next;
    (first, lookup(&client, key))
}

#[contractevent(topics = ["stock"], data_format = "single-value")]
pub struct Change<'a: 'b, 'b>
where
    'b: 'a,
{
    #[topic]
    pub version: &'static u32,
    #[topic]
    pub key: &'a u32,
    pub units: &'b u32,
}

fn report<'a>(e: &Env, item: &Change<'a, 'a>) -> Val {
    (*item).publish(e);
    item.data(e)
}

fn forward<'a>(e: &Env, item: Change<'a, 'a>) -> (u32, u32, Val) {
    let data = report(e, &item);
    (*item.key, *item.units, data)
}

#[contracttype]
pub struct Label {
    pub note: Option<Val>,
}

#[contractevent(topics = ["seen"])]
pub struct Seen<'a> {
    #[topic]
    pub mark: &'a Option<Val>,
    pub note: Option<Val>,
    pub reply: Result<Val, Error>,
    pub label: &'a Label,
    pub prior: Option<Result<Val, Error>>,
    pub review: Result<Option<Val>, Error>,
}

#[contractevent(topics = ["approval"])]
pub struct Approval<'a> {
    #[topic]
    pub revision: Option<&'static u32>,
    pub spender: Option<&'a Address>,
    pub amount: Option<&'a u32>,
    pub note: Option<&'a Val>,
}

#[contractevent(topics = ["swap"], data_format = "single-value")]
pub struct Swap<'a, 'b> {
    #[topic]
    pub vault: Address,
    pub trade: (&'a Address, &'b Address, i128, Option<&'b u32>),
}

#[contractevent(topics = ["offer"])]
pub struct Offer<'a> {
    pub details: Option<(&'a Address, u32, Option<&'a Val>)>,
}

fn flags<'a>(item: &Seen<'a>) -> u32 {
    let mut bits = 0u32;
    if item.mark.is_some() {
        bits += 1;
    }
    if item.note.is_some() {
        bits += 2;
    }
    if item.reply.is_ok() {
        bits += 4;
    }
    if item.label.note.is_some() {
        bits += 8;
    }
    if matches!(item.prior, Some(Ok(_))) {
        bits += 16;
    }
    if matches!(item.review, Ok(Some(_))) {
        bits += 32;
    }
    bits
}

#[contract]
pub struct Warehouse;

// The same spelling has three distinct meanings. The inherited method
// and derived constant refer to the override on their own trait.
#[contracttrait]
pub trait Bundles {
    const SCALE: u32 = 100;
    const PAIR: u32 = 2 * Self::SCALE;

    fn batches(n: u32) -> u32 {
        n / Self::SCALE
    }
}

#[contractimpl(contracttrait)]
impl Bundles for Warehouse {
    const SCALE: u32 = 10;
}

#[contractimpl]
impl Lookup for Warehouse {
    type Revision = u32;
    const VERSION: u32 = 23;

    fn read(e: Env, key: u32) -> u32 {
        inspect(e.storage(), key)
    }
}

const STAGE: Symbol = symbol_short!("stage");

#[contracttype]
#[derive(Clone, Default)]
pub enum Stage {
    Pending(u32),
    #[default]
    Open,
}

#[contracttype]
#[derive(Clone, Copy, Default)]
#[repr(u32)]
pub enum Level {
    Manual = 1,
    #[default]
    Automatic = 23,
}

#[contracterror]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u32)]
pub enum StageError {
    Invalid = 1,
    #[default]
    Missing = 5,
}

#[contractimpl]
impl Warehouse {
    const SCALE: u32 = 5;

    pub fn scales() -> (u32, u32, u32, u32, u32) {
        (
            Self::SCALE,
            <Self as Bundles>::SCALE,
            <Self as Lookup>::SCALE,
            Self::VERSION,
            Warehouse::PAIR,
        )
    }

    pub fn stage(e: Env, pending: Option<u32>) -> (bool, u32, bool, bool) {
        let store = e.storage().instance();
        if let Some(n) = pending {
            store.set(&STAGE, &Stage::Pending(n));
        }
        let current = store.get::<_, Stage>(&STAGE).unwrap_or_default();
        let amount = match current {
            Stage::Open => 0u32,
            Stage::Pending(n) => n,
        };
        (
            store.has(&STAGE),
            amount,
            matches!(Level::default(), Level::Automatic),
            matches!(StageError::default(), StageError::Missing),
        )
    }

    pub fn put(e: Env, key: u32, units: u32) -> (u32, u32, u32, u32) {
        let root = e.storage();
        let local: Shelf = root.instance();
        let counts = replace(local, key, units);
        let copy = inspect(root.clone(), key);
        (counts.0, counts.1, copy, inspect(root, key))
    }

    pub fn pair(e: Env, a: Address, b: Address, key: u32) -> (u32, u32, u32) {
        let mut calls = 0u32;
        let values = compare(
            Reader::new(&e, &{
                calls += 1;
                a
            }),
            b,
            key,
        );
        (values.0, values.1, calls)
    }

    pub fn notice(e: Env, key: u32, units: u32) -> (u32, u32, u32, Val) {
        let mut visits = 0u32;
        let event: Change<'_, '_> = Change {
            units: &units,
            version: &1u32,
            key: &{
                visits += 1;
                key
            },
        };
        let view: &Change<'_, '_> = &event;
        (*event.key, *view.units, visits, report(&e, view))
    }

    pub fn tags(e: Env, yes: bool) -> (u32, u32, u32, Val, Vec<Val>) {
        // Both branches encode the same SDK words, but their Rust
        // discriminants remain observable before and after publication.
        let note: Option<Val> = if yes {
            Some(Val::from_void().to_val())
        } else {
            None
        };
        let label = Label { note };
        let failure = Error::from_contract_error(7);
        let mut visits = 0u32;
        let event = Seen {
            mark: &note,
            prior: if yes {
                Some(Ok(Val::from_void().to_val()))
            } else {
                None
            },
            review: Ok(note),
            label: &label,
            note: {
                visits += 1;
                note
            },
            reply: if yes {
                Ok(failure.to_val())
            } else {
                Err(failure)
            },
        };
        let before = flags(&event);
        let topics = event.topics(&e);
        let data = event.data(&e);
        event.publish(&e);
        (before, flags(&event), visits, data, topics)
    }

    pub fn quoted(owner: Address, n: i128, until: u32) -> (i128, u32, u32, u32) {
        let args = TokenArgs::approve(&owner, &owner, &n, &until);
        let again = args;
        let (_, _, amount, end) = again;
        (
            *amount,
            *args.3,
            *end,
            *TokenArgs::approve(&owner, &owner, &n, &until).3,
        )
    }

    pub fn approve(
        e: Env,
        to: Address,
        amount: Option<u32>,
        include: bool,
    ) -> (bool, Val, Vec<Val>) {
        let empty = Val::from_void().to_val();
        let item: Approval<'_> = Approval {
            spender: if include { Some(&to) } else { None },
            amount: amount.as_ref(),
            revision: if include { Some(&7u32) } else { None },
            note: Some(&empty),
        };
        item.publish(&e);
        (item.note.is_some(), item.data(&e), item.topics(&e))
    }

    pub fn swap(
        e: Env,
        buyer: Address,
        seller: Address,
        amount: i128,
        until: Option<u32>,
    ) -> (u32, Val, Vec<Val>) {
        let mut visits = 0u32;
        let item: Swap<'_, '_> = Swap {
            trade: (
                &buyer,
                &seller,
                {
                    visits += 1;
                    amount
                },
                until.as_ref(),
            ),
            vault: {
                visits *= 2;
                e.current_contract_address()
            },
        };
        item.publish(&e);
        (visits, item.data(&e), item.topics(&e))
    }

    pub fn offer(e: Env, owner: Address, units: u32, active: bool) -> (u32, Val, bool) {
        let mut visits = 0u32;
        let empty = Val::from_void().to_val();
        let item = Offer {
            details: if active {
                Some((
                    &owner,
                    {
                        visits += 1;
                        units
                    },
                    Some(&empty),
                ))
            } else {
                None
            },
        };
        item.publish(&e);
        let present = if let Some(parts) = item.details {
            parts.2.is_some()
        } else {
            false
        };
        (visits, item.data(&e), present)
    }

    pub fn relay(e: Env, key: u32, units: u32) -> (u32, u32, u32, Val) {
        let mut visits = 0u32;
        let values = forward(
            &e,
            Change {
                units: &{
                    visits += 1;
                    units
                },
                version: &1u32,
                key: &{
                    visits += 1;
                    key
                },
            },
        );
        (values.0, values.1, visits, values.2)
    }
}
