//! Check the actual paired event guest against an independent protocol
//! trace. The source-level emits rule alone cannot check the order of the
//! bytes written for indexed fields or the arguments sent to the host.
use super::{ledger::mismatch, wasm::Reply, *};
use z3::ast::Ast;

pub(super) const SOURCE: &str = include_str!("../parity/eventmaps/contract.rt");

pub(super) fn guest(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(
        bytes,
        &[
            ("b", "j", 2), // symbol_new_from_linear_memory
            ("m", "b", 3), // sparse_map_new_from_linear_memory
            ("x", "1", 2), // contract_event
            ("m", "_", 0), // map_new
            ("m", "0", 3), // map_put
            ("m", "9", 3), // map_new_from_linear_memory
            ("a", "0", 1), // require_auth
            ("v", "g", 2), // vec_new_from_linear_memory
        ],
    )
}

pub(super) fn symbol(text: &str) -> BV {
    word(
        soroban_env_common::Symbol::try_from_small_str(text)
            .unwrap()
            .to_val()
            .get_payload(),
    )
}

struct Publication {
    method: &'static str,
    args: Vec<BV>,
    valid: Bool,
    auth: Option<BV>,
    topics: Vec<BV>,
    data: BV,
    result: BV,
}

fn violation(module: &Module<'_>, event: Publication) -> Bool {
    let handle = BV::new_const("topics_handle", 32).concat(u32v(75));
    let [auth, allocate, publish] = ["auth_trap", "vector_trap", "event_trap"].map(Bool::new_const);
    let mut replies = vec![];
    if event.auth.is_some() {
        replies.push(Reply {
            import: 6,
            word: word(2),
            trap: auth.clone(),
        });
    }
    replies.push(Reply {
        import: 7,
        word: handle.clone(),
        trap: allocate.clone(),
    });
    replies.push(Reply {
        import: 2,
        word: word(2),
        trap: publish.clone(),
    });
    let (out, trace) = module.scripted(event.method, &event.args, &replies);
    let mut wrong = vec![];
    let mut ready = event.valid;
    let mut calls = trace.iter();
    if let Some(seller) = event.auth {
        wrong.push(mismatch(calls.next().unwrap(), &ready, &[seller]));
        ready = Bool::and(&[ready, auth.not()]);
    }
    let vector = calls.next().unwrap();
    // The scratch area is private. Require an in-bounds, aligned pointer
    // argument encoded as a U32Val and read the bytes at that exact offset.
    let offset = vector.args[0].simplify().as_u64().unwrap() >> 32;
    assert_eq!(offset % 8, 0);
    assert!(offset + 8 * event.topics.len() as u64 <= 65536);
    let address = word((offset << 32) | 4);
    let count = word(((event.topics.len() as u64) << 32) | 4);
    wrong.push(mismatch(vector, &ready, &[address, count]));
    for (i, topic) in event.topics.iter().enumerate() {
        let input = vector.word_at(offset + 8 * i as u64);
        wrong.push(Bool::and(&[ready.clone(), input.ne(topic)]));
    }
    let emit = Bool::and(&[ready, allocate.not()]);
    wrong.push(mismatch(
        calls.next().unwrap(),
        &emit,
        &[handle, event.data],
    ));
    wrong.push(inequivalence(
        out,
        Outcome {
            word: event.result,
            trap: Bool::or(&[emit.not(), publish]),
        },
    ));
    Bool::or(&wrong)
}

#[test]
fn the_authorized_seller_and_exact_fields_reach_the_event_host_in_order() {
    let source = artifact(SOURCE);
    let [seller, offer, part, units] =
        ["seller", "offer", "part", "units"].map(|name| BV::new_const(name, 64));
    let valid = Bool::and(&[
        seller.extract(31, 0).eq(u32v(77)),
        offer.extract(31, 0).eq(u32v(4)),
        part.extract(31, 0).eq(u32v(4)),
        units.extract(31, 0).eq(u32v(4)),
    ]);
    let obligation = Publication {
        method: "fill",
        args: vec![seller.clone(), offer.clone(), part.clone(), units.clone()],
        valid,
        auth: Some(seller.clone()),
        topics: vec![symbol("sale"), symbol("fill"), seller, offer, part],
        data: units.clone(),
        result: units,
    };
    unsat(
        "borrowed event fields, authorization and every host failure",
        violation(&guest(&source), obligation),
    );
}

fn page() -> Publication {
    let first = BV::new_const("first_order", 64);
    let id = first.extract(63, 32);
    let valid = Bool::and(&[
        first.extract(31, 0).eq(u32v(4)),
        id.bvule(u32v(u32::MAX - 11)),
    ]);
    let mut topics = vec![symbol("orders")];
    topics.extend((0..12).map(|n| id.bvadd(u32v(n)).concat(u32v(4))));
    Publication {
        method: "page",
        args: vec![first],
        valid,
        auth: None,
        topics,
        data: word(2),
        result: word(2),
    }
}

#[test]
fn all_thirteen_topics_and_a_unit_event_match_their_wire_forms() {
    let source = artifact(SOURCE);
    let guest = guest(&source);
    unsat(
        "thirteen indexed words or overflow before any event",
        violation(&guest, page()),
    );
    unsat(
        "unit event",
        violation(
            &guest,
            Publication {
                method: "reset",
                args: vec![],
                valid: Bool::from_bool(true),
                auth: None,
                topics: vec![symbol("reset")],
                data: word(2),
                result: word(2),
            },
        ),
    );
}

#[test]
fn repeating_one_indexed_order_gives_a_counterexample() {
    let source = SOURCE.replace("id10: first + 10", "id10: first + 9");
    let bytes = compile_unverified(&source).unwrap().wasm;
    assert_eq!(
        solver_for(violation(&guest(&bytes), page())).check(),
        SatResult::Sat
    );
}
