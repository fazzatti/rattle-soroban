use crate::Pair;
use soroban_sdk::{
    symbol_short,
    testutils::Address as _,
    xdr::{ContractEventBody, ScVal},
    Address, IntoVal, Map, Symbol, Val,
};

#[test]
fn sparse_event_maps_omit_only_wire_void() {
    let p = Pair::new("eventmaps");
    let e = p.env();
    let cases: [Val; 4] = [
        ().into_val(e),
        false.into_val(e),
        0u32.into_val(e),
        true.into_val(e),
    ];
    for tag in cases {
        for note in [None, Some(0u32), Some(u32::MAX)] {
            let mut dense = Map::<Symbol, Val>::new(e);
            dense.set(symbol_short!("id"), 0u32.into_val(e));
            let mut sparse = dense.clone();
            dense.set(symbol_short!("note"), note.into_val(e));
            dense.set(symbol_short!("tag"), tag);
            if note.is_some() {
                sparse.set(symbol_short!("note"), note.into_val(e));
            }
            if !tag.is_void() {
                sparse.set(symbol_short!("tag"), tag);
            }
            p.returns("automatic", (0u32, note, tag), sparse);
            p.returns("dense", (0u32, note, tag), dense);
        }
    }
}

#[test]
fn an_event_with_only_topics_can_use_a_void_payload() {
    let p = Pair::new("eventmaps");
    p.returns("beat", (0u32,), ());
    p.returns("beat", (u32::MAX,), ());
}

#[test]
fn borrowing_the_seller_keeps_authorization_and_all_five_topics() {
    let p = Pair::new("eventmaps");
    let seller = Address::generate(p.env());
    let args = (seller, 37u32, 2u32, u32::MAX);
    p.rejects("fill", args.clone());
    p.env().mock_all_auths();
    p.rattle.env.mock_all_auths();
    p.returns("fill", args, u32::MAX);
    let state = p.rust.state();
    let ContractEventBody::V0(fill) = &state.events.0.last().unwrap().event.body;
    assert_eq!(fill.topics.len(), 5);
    assert_eq!(fill.topics[3], ScVal::U32(37));
    assert_eq!(fill.topics[4], ScVal::U32(2));
    assert_eq!(fill.data, ScVal::U32(u32::MAX));
}

#[test]
fn the_prefix_and_twelve_order_ids_are_published_in_order() {
    let p = Pair::new("eventmaps");
    for first in [0u32, u32::MAX - 11] {
        p.returns("page", (first,), ());
        let state = p.rust.state();
        let ContractEventBody::V0(page) = &state.events.0.last().unwrap().event.body;
        let [ScVal::Symbol(name), ids @ ..] = page.topics.as_slice() else {
            panic!("missing page prefix");
        };
        assert_eq!(name.0.as_slice(), b"orders");
        assert_eq!(ids.len(), 12);
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(id, &ScVal::U32(first + i as u32));
        }
        assert_eq!(page.data, ScVal::Void);
    }
    p.rejects("page", (u32::MAX - 10,));
    p.returns("reset", (), ());
    let state = p.rust.state();
    let ContractEventBody::V0(reset) = &state.events.0.last().unwrap().event.body;
    assert_eq!(reset.topics.len(), 1);
    assert_eq!(reset.data, ScVal::Void);
}
