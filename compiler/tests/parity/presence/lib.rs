#![no_std]
use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, Env, Error, FromVal,
    IntoVal, Map, Symbol, TryFromVal, TryIntoVal, Val, Vec,
};

const CELL: Symbol = symbol_short!("CELL");

#[contracttype]
pub struct Cell {
    pub item: Option<Val>,
    pub owner: u32,
}

const NOTE: Symbol = symbol_short!("NOTE");

#[contracttype]
pub struct Note {
    pub mark: Option<Val>,
    pub reply: Result<Val, Error>,
}

fn make_note(v: Val, w: Val) -> Note {
    Note {
        mark: Some(v),
        reply: Ok(w),
    }
}

fn new_note(_prior: Option<Note>) -> Note {
    make_note(
        Val::from_void().to_val(),
        Error::from_contract_error(7).to_val(),
    )
}

#[contracttype]
pub struct Marker(pub Option<Val>);

#[contracttype]
pub enum Packet {
    Pair(Marker, Result<Val, Error>),
    Idle,
}

fn observe_packet(packet: &Packet) -> (bool, bool) {
    match packet {
        Packet::Pair(mark, reply) => (mark.0.is_some(), reply.is_ok()),
        Packet::Idle => (false, false),
    }
}

#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum QuoteError {
    Expired = 3,
}

type Quote = Result<Option<Val>, QuoteError>;

#[contracttype]
pub struct Envelope {
    pub reply: Result<Val, QuoteError>,
}

#[contract]
pub struct Presence;

#[contractimpl]
impl Presence {
    pub fn inspect(items: Vec<Val>, index: u32) -> (bool, bool, bool) {
        let direct: Option<Val> = items.get(index);
        let checked = items.try_get(index).unwrap();
        let empty = checked.is_some_and(|v| v.is_void());
        (direct.is_some(), checked.is_some(), empty)
    }

    pub fn withdraw(items: Vec<Val>) -> (bool, bool, u32) {
        let mut remaining = items;
        let first = remaining.pop_front();
        let last = remaining.try_pop_back().unwrap();
        (first.is_some(), last.is_some(), remaining.len())
    }

    pub fn lookup(prices: Map<u32, Option<u32>>, key: u32) -> (u32, u32) {
        match prices.try_get(key) {
            Ok(None) => (0, 0),
            Ok(Some(None)) => (1, 0),
            Ok(Some(Some(amount))) => (2, amount),
            Err(_) => (3, 0),
        }
    }

    pub fn marker(items: Vec<()>) -> (u32, u32) {
        let mut queue = items;
        let state = match queue.try_pop_front() {
            Ok(None) => 0u32,
            Ok(Some(_)) => 1u32,
            Err(_) => 2u32,
        };
        (state, queue.len())
    }

    pub fn ledger(env: Env, save: bool) -> (bool, bool) {
        let slot = env.storage().instance();
        if save {
            slot.set(&7u32, &Val::from_void().to_val());
        } else {
            slot.remove(&7u32);
        }
        let entry: Option<Val> = slot.get(&7u32);
        (entry.is_some(), entry.is_some_and(|item| item.is_void()))
    }

    pub fn optional(v: Val) -> Option<Val> {
        Some(v)
    }

    pub fn outcome(code: u32, reject: bool) -> Result<Val, Error> {
        if reject {
            Ok(Error::from_contract_error(code).to_val())
        } else {
            Ok(Val::from_u32(code).to_val())
        }
    }

    pub fn local(v: Val, reject: bool) -> (bool, bool) {
        let error = Error::from_contract_error(7);
        let created: Result<Val, Error> = if reject {
            Err(error)
        } else {
            Ok(error.to_val())
        };
        let supplied: Result<Val, Error> = if reject { Err(error) } else { Ok(v) };
        (created.is_ok(), supplied.is_ok())
    }

    pub fn snapshot(e: Env, v: Val, owner: u32) -> (bool, bool, bool, u32) {
        let value = Cell {
            item: Some(v),
            owner,
        };
        let present = value.item.is_some();
        let raw: Val = value.item.into_val(&e);
        let state = e.storage().instance();
        state.set(&CELL, &value);
        let restored: Cell = state.get(&CELL).unwrap();
        (
            present,
            raw.is_void(),
            restored.item.is_none(),
            restored.owner,
        )
    }

    pub fn carried(e: Env, v: Val, error: bool, active: bool) -> (bool, bool, bool, bool) {
        let word = if error {
            Error::from_contract_error(7).to_val()
        } else {
            Val::from_u32(7).to_val()
        };
        let packet = if active {
            Packet::Pair(Marker(Some(v)), Ok(word))
        } else {
            Packet::Idle
        };
        let before = observe_packet(&packet);
        let raw: Val = packet.into_val(&e);
        let decoded = Packet::from_val(&e, &raw);
        let after = observe_packet(&decoded);
        (before.0, before.1, after.0, after.1)
    }

    pub fn handoff(v: Val, w: Val) -> (bool, bool) {
        let note = make_note(v, w);
        (note.mark.is_some(), note.reply.is_ok())
    }

    pub fn fallback(e: Env, save: bool, empty: bool) -> (bool, bool) {
        let state = e.storage().instance();
        if save {
            let entry = make_note(Val::from_u32(1).to_val(), Val::from_u32(2).to_val());
            state.set(&NOTE, &entry);
        } else {
            state.remove(&NOTE);
        }
        let reason = Error::from_contract_error(7);
        let default = if empty {
            Note {
                mark: None,
                reply: Err(reason),
            }
        } else {
            make_note(Val::from_void().to_val(), reason.to_val())
        };
        let note: Note = state.get(&NOTE).unwrap_or(default);
        (note.mark.is_none(), note.reply.is_err())
    }

    pub fn refresh(e: Env) -> (bool, bool, bool, bool) {
        let state = e.storage().instance();
        let fresh = state.update(&NOTE, new_note);
        let saved: Note = state.get(&NOTE).unwrap();
        (
            fresh.mark.is_some(),
            fresh.reply.is_ok(),
            saved.mark.is_none(),
            saved.reply.is_err(),
        )
    }

    pub fn quote(e: Env, raw: Val, submit: bool) -> (bool, u32, u32) {
        let request: Quote = if submit {
            Ok(Some(raw))
        } else {
            Err(QuoteError::Expired)
        };
        let selected = matches!(request, Ok(Some(_)));
        let encoded: Val = request.into_val(&e);
        let reply: Result<Quote, Error> = encoded.try_into_val(&e);
        match reply {
            Ok(Ok(None)) => (selected, 0, 0),
            Ok(Ok(Some(_))) => (selected, 1, 0),
            Ok(Err(QuoteError::Expired)) => (selected, 2, 3),
            Err(error) => (selected, 3, error.get_code()),
        }
    }

    pub fn accept(e: Env, raw: Val) -> bool {
        let message = Envelope { reply: Ok(raw) };
        let encoded: Val = message.into_val(&e);
        let state = e.storage().persistent();
        state.set(&5u32, &encoded);
        let saved: Val = state.get(&5u32).unwrap();
        Envelope::try_from_val(&e, &saved).is_ok()
    }

    pub fn forward(e: Env, raw: Val, amount: u32) -> bool {
        let reply: Result<Val, QuoteError> = Ok(raw);
        let key: Val = reply.into_val(&e);
        let state = e.storage().temporary();
        state.set(&raw, &amount);
        let saved: Option<u32> = state.get(&key);
        saved == Some(amount)
    }
}
