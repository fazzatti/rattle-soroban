//! Decode raw vector words into a tuple with a typed error member.
//! Check the Wasm boundary, including an exact Error return word.
use super::*;
use wasmparser::{Operator, Parser, Payload};
const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, contracterror, Env, Error, TryIntoVal, Val};
#[contracterror] #[derive(Clone,Copy,Debug)] #[repr(u32)]
pub enum PriceError { Expired = 3 }
#[contract] pub struct Kernel;
#[contractimpl] impl Kernel {
    pub fn decode(e:Env, raw:Val)->Val reads {} {
        let parsed:Result<(Result<u32,PriceError>,bool),Error> = raw.try_into_val(&e);
        match parsed {
            Ok(_) => Val::TRUE.to_val(),
            Err(reason) => reason.to_val(),
        }
    }
}"#;

const VECTOR: u64 = 75;
const EXPIRED: u64 = (3 << 32) | 3;
const WRONG: u64 = (8 << 32) | (8 << 8) | 3; // Value/UnexpectedType
const PAIR: u64 = (2 << 32) | 4;

fn disagreement(bytes: &[u8], raw: &BV, len: &BV, fields: &[BV; 2]) -> Bool {
    use ledger::mismatch;
    use wasm::Reply;

    let mut module = Module::with_imports(bytes, &[("v", "h", 3), ("v", "1", 2), ("v", "g", 2)]);
    let [price, live] = fields;
    let vector = raw.extract(31, 0).eq(u32v(VECTOR as u32));
    let arity = len.eq(u32v(2));
    let category = price.extract(7, 0);
    let error = category.eq(BV::from_u64(3, 8));
    let known = price.eq(word(EXPIRED));
    let price_ok = Bool::or(&[price.extract(31, 0).eq(u32v(4)), known.clone()]);
    let fields_ok = Bool::and(&[price_ok, live.bvule(word(1))]);
    // The first invalid field decides the error. An undeclared Error
    // is returned intact even if the subsequent Boolean is malformed.
    let forward = Bool::and(&[error, known.not()]);
    let rejected = forward.ite(price, &word(WRONG));
    let result = vector.ite(&fields_ok.ite(&word(1), &rejected), &word(WRONG));

    // Only immediate values pass both checks. A second unpack on this
    // path must preserve them. On a failed probe, rereading an object
    // may assign a different relative handle.
    let object = Bool::and(&[
        category.bvuge(BV::from_u64(64, 8)),
        category.bvult(BV::from_u64(80, 8)),
    ]);
    let handle = BV::new_const("tuple_reread", 32).concat(category.zero_ext(24));
    let allocated = BV::new_const("tuple_allocation", 32).concat(u32v(VECTOR as u32));
    let fail = |id| Bool::new_const(format!("tuple_fail_{id}"));
    let replies = [
        Reply {
            import: 0,
            word: word(2),
            trap: Bool::or(&[arity.not(), fail(0)]),
        },
        Reply {
            import: 0,
            word: word(2),
            trap: fail(1),
        },
        Reply {
            import: 2,
            word: allocated,
            trap: fail(2),
        },
        Reply {
            import: 1,
            word: object.ite(&handle, price),
            trap: fail(3),
        },
    ];
    module.vector_pair(0, fields.clone());
    module.vector_pair(1, fields.clone());
    let (actual, events) = module.scripted("decode", std::slice::from_ref(raw), &replies);
    let read = Bool::and(&[vector.clone(), replies[0].trap.not()]);
    let decode = Bool::and(&[read.clone(), fields_ok.clone()]);
    let pack = Bool::and(&[decode.clone(), replies[1].trap.not()]);
    let inspect = Bool::and(&[read, fields_ok.not()]);
    let unpack = [raw.clone(), word(4), word(PAIR)];
    let guards = [&vector, &decode, &pack, &inspect];
    let trap = Bool::or(
        &guards
            .iter()
            .zip(&replies)
            .map(|(g, r)| Bool::and(&[(*g).clone(), r.trap.clone()]))
            .collect::<Vec<_>>(),
    );
    Bool::or(&[
        mismatch(&events[0], &vector, &unpack),
        mismatch(&events[1], &decode, &unpack),
        mismatch(&events[2], &pack, &[word(4), word(PAIR)]),
        Bool::and(&[
            pack,
            Bool::or(&[
                events[2].word_at(0).ne(price),
                events[2].word_at(8).ne(live),
            ]),
        ]),
        mismatch(&events[3], &inspect, &[raw.clone(), word(4)]),
        inequivalence(actual, Outcome { word: result, trap }),
    ])
}

#[test]
fn probe_unpack_and_typed_error_priority_match_every_word() {
    let raw = BV::new_const("tuple_word", 64);
    let len = BV::new_const("tuple_length", 32);
    let fields = [BV::new_const("price", 64), BV::new_const("live", 64)];
    unsat(
        "two-field tuple arity and conversion",
        disagreement(&artifact(SOURCE), &raw, &len, &fields),
    );
}

// Wasmi provides a separate concrete check of the unpack requests and
// the result selected by the two emitted versions of the probe.
fn replay(bytes: &[u8], fields: &[u64]) -> Result<u64, wasmi::Error> {
    use wasmi::{Caller, Engine, Linker, Store};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes)?;
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            "v",
            "h",
            |mut c: Caller<'_, Vec<u64>>, raw: i64, ptr: i64, count: i64| {
                assert_eq!((raw as u64, ptr, count as u64), (VECTOR, 4, PAIR));
                if c.data().len() != 2 {
                    return Err(wasmi::Error::new("wrong tuple arity"));
                }
                let pair = [c.data()[0].to_le_bytes(), c.data()[1].to_le_bytes()].concat();
                c.get_export("memory")
                    .unwrap()
                    .into_memory()
                    .unwrap()
                    .write(&mut c, 0, &pair)
                    .unwrap();
                Ok(2i64)
            },
        )
        .unwrap();
    linker
        .func_wrap("v", "1", |c: Caller<'_, Vec<u64>>, raw: i64, index: i64| {
            assert_eq!((raw as u64, index), (VECTOR, 4));
            c.data()[0] as i64
        })
        .unwrap();
    linker
        .func_wrap("v", "g", |c: Caller<'_, Vec<u64>>, ptr: i64, count: i64| {
            assert_eq!((ptr, count as u64), (4, PAIR));
            let mut pair = [0; 16];
            c.get_export("memory")
                .unwrap()
                .into_memory()
                .unwrap()
                .read(&c, 0, &mut pair)
                .unwrap();
            assert_eq!(pair[..8], c.data()[0].to_le_bytes());
            assert_eq!(pair[8..], c.data()[1].to_le_bytes());
            (1i64 << 32) | 75
        })
        .unwrap();
    let mut store = Store::new(&engine, fields.to_vec());
    let instance = linker.instantiate_and_start(&mut store, &module)?;
    let decode = instance.get_typed_func::<i64, i64>(&store, "decode")?;
    Ok(decode.call(&mut store, VECTOR as i64)? as u64)
}

#[test]
fn reusing_the_first_field_in_the_probe_changes_a_valid_reply() {
    let bytes = artifact(SOURCE);
    let mut sites = vec![];
    for part in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = part.unwrap() else {
            continue;
        };
        let mut ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets();
        while let Some(op) = ops.next() {
            if let (Operator::I32Const { value: 8 }, at) = op.unwrap() {
                if matches!(ops.next().unwrap().unwrap().0, Operator::I64Load { .. }) {
                    sites.push(at + 1);
                }
            }
        }
    }
    // Change only the probe. Keep the subsequent conversion independent.
    assert_eq!(sites.len(), 2);
    let mut changed = bytes.clone();
    assert_eq!(changed[sites[0]], 8);
    changed[sites[0]] = 0;

    let fields = [
        BV::new_const("tuple_price", 64),
        BV::new_const("tuple_active", 64),
    ];
    let s = solver_for(disagreement(&changed, &word(VECTOR), &u32v(2), &fields));
    for i in 0..4 {
        s.assert(Bool::new_const(format!("tuple_fail_{i}")).not());
    }
    s.assert(fields[0].extract(31, 0).eq(u32v(4)));
    s.assert(fields[1].bvule(word(1)));
    assert_eq!(s.check(), SatResult::Sat);
    let model = s.get_model().unwrap();
    let witness = fields.map(|v| model.eval(&v, true).unwrap().as_u64().unwrap());
    assert_eq!(replay(&bytes, &witness).unwrap(), 1);
    assert_eq!(replay(&changed, &witness).unwrap(), WRONG);
    assert_eq!(replay(&bytes, &[EXPIRED, 1]).unwrap(), 1);
    assert_eq!(replay(&bytes, &[EXPIRED, 2]).unwrap(), WRONG);
    let unknown = (u64::from(u32::MAX) << 32) | 3;
    assert_eq!(replay(&bytes, &[unknown, 2]).unwrap(), unknown);
    assert_eq!(
        replay(&bytes, &[EXPIRED | (8 << 8), 1]).unwrap(),
        EXPIRED | (8 << 8)
    );
    assert!(replay(&bytes, &[unknown]).is_err());
    assert!(replay(&bytes, &[EXPIRED, 1, 2]).is_err());
}
