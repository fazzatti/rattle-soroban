//! Observe a private record through two different readers. The loader may
//! keep a descriptor between Wasm functions, but the storage and return
//! values, validation order and field names are all Soroban words or bytes.
use super::ledger::mismatch;
use super::wasm::{Event, Reply};
use super::*;
use wasmparser::{Operator, Parser, Payload};
use z3::ast::Ast;

// Reverse declaration order versus the SDK's sorted wire keys. Distinct
// fallback and expired records make an overwritten live view observable.
const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracttype,Env};
#[contracttype] pub struct Entry { pub until:u32, pub amount:i128 }

fn load(e:&Env, key:u32) -> Entry {
    let item = e.storage().temporary().get::<_,Entry>(&key)
        .unwrap_or(Entry { until:41, amount:17 });
    if item.until < e.ledger().sequence() {
        Entry { until:5, amount:3 }
    } else { item }
}

#[contract] pub struct Kernel;
#[contractimpl] impl Kernel {
    pub fn amount(e:Env, key:u32) -> i128 reads { temporary[key] } {
        load(&e,key).amount
    }
    pub fn deadline(e:Env, key:u32) -> u32 reads { temporary[key] } {
        load(&e,key).until
    }
}"#;

fn number(n: u32) -> BV {
    u32v(n).concat(u32v(4))
}

fn tag(v: &BV, t: u32) -> Bool {
    v.extract(31, 0).eq(u32v(t))
}

// Inspect memory at the call, before the host writes either field. Demand
// static, in-bounds descriptors disjoint from the two-word output area.
fn unpack_request(event: &Event, enabled: &Bool, map: BV) -> Bool {
    let offset = |v: BV, n: u32| {
        let start = v.simplify().as_u64().expect("static pointer");
        assert!(start + u64::from(n) <= 65_536);
        start as u32
    };
    let table = offset(event.args[1].extract(63, 32), 16);
    let dst = offset(event.args[2].extract(63, 32), 16);
    assert!(dst + 16 <= table || table + 16 <= dst);
    let mut wrong = vec![];
    for (i, name) in ["amount", "until"].iter().enumerate() {
        let pair = event.word_at(u64::from(table) + i as u64 * 8);
        let len = name.len() as u32;
        let at = offset(pair.extract(31, 0), len);
        assert!(dst + 16 <= at || at + len <= dst);
        wrong.push(pair.extract(63, 32).ne(u32v(len)));
        for (j, byte) in name.bytes().enumerate() {
            let actual = event.memory.select(&u32v(at + j as u32)).as_bv().unwrap();
            wrong.push(actual.ne(BV::from_u64(byte.into(), 8)));
        }
    }
    Bool::or(&[
        mismatch(
            event,
            enabled,
            &[map, number(table), number(dst), number(2)],
        ),
        Bool::and(&[enabled.clone(), Bool::or(&wrong)]),
    ])
}

fn violation(bytes: &[u8], export: &str) -> Bool {
    // No map construction or second host access to project a field.
    let mut module = Module::with_imports(
        bytes,
        &[("l", "0", 2), ("l", "1", 2), ("m", "c", 4), ("x", "3", 0)],
    );
    let [key, map, amount, until] = ["key", "map", "amount", "until"].map(|n| BV::new_const(n, 64));
    let present = Bool::new_const("present");
    let now = BV::new_const("ledger", 32);
    let [has, get, unpack, clock] =
        ["has_failed", "get_failed", "unpack_failed", "clock_failed"].map(Bool::new_const);
    module.map_pair(2, [amount.clone(), until.clone()]);
    let (actual, events) = module.scripted(
        export,
        std::slice::from_ref(&key),
        &[
            Reply {
                import: 0,
                word: flag(present.clone(), 64),
                trap: has.clone(),
            },
            Reply {
                import: 1,
                word: map.clone(),
                trap: get.clone(),
            },
            Reply {
                import: 2,
                word: word(2),
                trap: unpack.clone(),
            },
            Reply {
                import: 3,
                word: now.concat(u32v(4)),
                trap: clock.clone(),
            },
        ],
    );

    // Only successful has and sequence replies are typed by the host.
    // Either missing sparse field can be Void. Both tags must pass even
    // for an expired entry and for a reader that discards the amount.
    let start = tag(&key, 4);
    let probe = Bool::and(&[start.clone(), has.not()]);
    let fetch = Bool::and(&[probe.clone(), present.clone()]);
    let decode = Bool::and(&[fetch.clone(), get.not(), tag(&map, 76)]);
    let integer = Bool::or(&[
        amount.extract(7, 0).eq(BV::from_u64(11, 8)),
        tag(&amount, 69),
    ]);
    let valid = Bool::and(&[decode.clone(), unpack.not(), integer, tag(&until, 4)]);
    let read_clock = Bool::or(&[valid, Bool::and(&[probe, present.not()])]);
    let expiry = present.ite(&until.extract(63, 32), &u32v(41));
    let live = now.bvule(&expiry);
    let value = match export {
        "amount" => live.ite(
            &present.ite(&amount, &word((17 << 8) | 11)),
            &word((3 << 8) | 11),
        ),
        "deadline" => live.ite(&expiry.concat(u32v(4)), &number(5)),
        _ => unreachable!(),
    };
    let trap = Bool::or(&[read_clock.not(), clock]);
    let slot = [key, word(0)];
    Bool::or(&[
        mismatch(&events[0], &start, &slot),
        mismatch(&events[1], &fetch, &slot),
        unpack_request(&events[2], &decode, map),
        events[3].enabled.xor(&read_clock),
        inequivalence(actual, Outcome { word: value, trap }),
    ])
}

#[test]
fn private_loader_validates_every_field_and_projects_through_the_last_live_ledger() {
    let bytes = artifact(SOURCE);
    for export in ["amount", "deadline"] {
        require_unsat(export, memory_solver_for(violation(&bytes, export)));
    }
}

// Replace just the i128 object tag test by the u128 object tag. Both
// constants have the same signed LEB length, leaving offsets unchanged.
fn wrong_amount_tag(bytes: &mut [u8]) {
    let mut sites = Vec::new();
    for item in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I32Const { value: 69 }, at) = op.unwrap() {
                    sites.push(at);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let at = sites[0];
    assert_eq!(&bytes[at..at + 3], &[0x41, 0xc5, 0x00]);
    bytes[at + 1] = 0xc4;
}

// Replay a concrete hit using Wasmi independently of the symbolic decoder.
// The map and integer objects are opaque handles.
fn replay(bytes: &[u8], export: &str, amount: i64, now: u32) -> (Option<i64>, bool) {
    use wasmi::{Caller, Engine, Linker, Store};
    const KEY: i64 = (9 << 32) | 4;
    const MAP: i64 = (1 << 32) | 76;
    const UNTIL: i64 = (41 << 32) | 4;
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::<bool>::new(&engine);
    for (name, answer) in [("0", 1), ("1", MAP)] {
        linker
            .func_wrap("l", name, move |key: i64, domain: i64| {
                assert_eq!((key, domain), (KEY, 0));
                answer
            })
            .unwrap();
    }
    linker
        .func_wrap(
            "m",
            "c",
            move |mut c: Caller<'_, bool>, map: i64, _names: i64, dst: i64, count: i64| {
                assert_eq!((map, dst as u32, count), (MAP, 4, (2 << 32) | 4));
                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                let fields = [amount.to_le_bytes(), UNTIL.to_le_bytes()].concat();
                memory.write(&mut c, (dst >> 32) as usize, &fields).unwrap();
                2i64
            },
        )
        .unwrap();
    linker
        .func_wrap("x", "3", move |mut c: Caller<'_, bool>| {
            *c.data_mut() = true;
            (i64::from(now) << 32) | 4
        })
        .unwrap();
    let mut store = Store::new(&engine, false);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let method = instance.get_typed_func::<i64, i64>(&store, export).unwrap();
    let value = method.call(&mut store, KEY).ok();
    (value, store.into_data())
}

#[test]
fn an_expired_record_with_a_bad_unobserved_amount_still_traps_before_reading_the_clock() {
    let bytes = artifact(SOURCE);
    let mut mutant = bytes.clone();
    wrong_amount_tag(&mut mutant);
    let solver = memory_solver_for(violation(&mutant, "deadline"));
    assert_eq!(solver.check(), SatResult::Sat);

    let signed = (3 << 32) | 69;
    let unsigned = (3 << 32) | 68;
    assert_eq!(replay(&bytes, "amount", signed, 41), (Some(signed), true));
    assert_eq!(
        replay(&bytes, "amount", signed, 42),
        (Some((3 << 8) | 11), true)
    );
    for bad in [2, unsigned] {
        assert_eq!(replay(&bytes, "deadline", bad, 42), (None, false));
    }
    assert_eq!(
        replay(&mutant, "deadline", unsigned, 42),
        (Some((5 << 32) | 4), true)
    );
}
