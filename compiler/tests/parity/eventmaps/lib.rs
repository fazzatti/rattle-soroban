#![no_std]
use soroban_sdk::{contract, contractevent, contractimpl, Address, Env, Event, Val};

#[contractevent]
pub struct DefaultMap {
    pub id: u32,
    pub note: Option<u32>,
    pub tag: Val,
}

#[contractevent(data_format = "map", sparse = "false")]
pub struct DenseMap {
    pub tag: Val,
    pub note: Option<u32>,
    pub id: u32,
}

#[contractevent(data_format = "single-value")]
pub struct Heartbeat {
    #[topic]
    pub id: u32,
}

#[contractevent(topics = ["sale", "fill"], data_format = "single-value")]
pub struct Fill<'a> {
    #[topic]
    pub seller: &'a Address,
    #[topic]
    pub offer: u32,
    #[topic]
    pub part: u32,
    #[data]
    pub units: &'a u32,
}

#[contractevent(topics = ["orders"], data_format = "single-value")]
pub struct OrderPage {
    #[topic]
    pub id0: u32,
    #[topic]
    pub id1: u32,
    #[topic]
    pub id2: u32,
    #[topic]
    pub id3: u32,
    #[topic]
    pub id4: u32,
    #[topic]
    pub id5: u32,
    #[topic]
    pub id6: u32,
    #[topic]
    pub id7: u32,
    #[topic]
    pub id8: u32,
    #[topic]
    pub id9: u32,
    #[topic]
    pub id10: u32,
    #[topic]
    pub id11: u32,
}

#[contractevent(data_format = "single-value")]
pub struct Reset;

#[contract]
pub struct History {}

#[contractimpl]
impl<'a> History {
    pub fn automatic(env: Env, id: u32, note: Option<u32>, tag: Val) -> Val {
        let event = DefaultMap { id, note, tag };
        DefaultMap::publish(&event, &env);
        <DefaultMap as Event>::data(&event, &env)
    }

    pub fn dense(env: Env, id: u32, note: Option<u32>, tag: Val) -> Val {
        let event = DenseMap { id, note, tag };
        <DenseMap as Event>::publish(&event, &env);
        DenseMap::data(&event, &env)
    }

    pub fn beat(env: Env, id: u32) -> Val {
        let event = Heartbeat { id };
        event.publish(&env);
        event.data(&env)
    }

    pub fn fill(env: Env, seller: &'a Address, offer: u32, part: u32, units: &'a u32) -> u32 {
        seller.require_auth();
        let event = Fill {
            seller,
            offer,
            part,
            units,
        };
        <Fill<'_> as Event>::publish(&event, &env);
        *units
    }

    pub fn page(env: Env, first: u32) {
        OrderPage {
            id0: first,
            id1: first + 1,
            id2: first + 2,
            id3: first + 3,
            id4: first + 4,
            id5: first + 5,
            id6: first + 6,
            id7: first + 7,
            id8: first + 8,
            id9: first + 9,
            id10: first + 10,
            id11: first + 11,
        }
        .publish(&env);
    }

    pub fn reset(env: Env) {
        Reset::publish(&Reset, &env);
    }
}
